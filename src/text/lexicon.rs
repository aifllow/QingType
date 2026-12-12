use super::{rank, rx, terms};
use crate::config;
use serde::Deserialize;
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{Read, Write},
    os::unix::fs::MetadataExt,
    sync::{Arc, LazyLock, Mutex},
    time::Instant,
};
use tempfile::NamedTempFile;

pub const MAX_BYTES: usize = 4 * 1024 * 1024;
const INVALID: &str = "词库格式不正确，保留原版";
const FILE: &str = "lexicon-v2.json";
const BUNDLED: &[u8] = include_bytes!("../../lexicon/v2/2.json");

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pack {
    version: u32,
    #[serde(default)]
    dictionary: rank::Dictionary,
    #[serde(default)]
    supplement: Supplement,
    #[serde(default)]
    collocations: HashMap<String, HashMap<String, u8>>,
    #[serde(default)]
    sources: Vec<Source>,
    model: Option<rank::Model>,
    #[serde(default)]
    groups: Vec<Group>,
    #[serde(default)]
    phrases: HashMap<String, String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Group {
    names: Vec<String>,
    cues: Vec<String>,
    #[serde(default)]
    aliases: HashMap<String, String>,
}

pub type Supplement = HashMap<String, (String, u8)>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    name: String,
    license: String,
    url: String,
    sha256: String,
}

impl Source {
    pub fn valid(&self) -> bool {
        !self.name.is_empty()
            && !self.license.is_empty()
            && self.url.starts_with("https://")
            && self.sha256.len() == 64
            && self.sha256.bytes().all(|c| c.is_ascii_hexdigit())
    }
}

pub fn valid_supplement(words: &Supplement) -> bool {
    words.len() <= 30000
        && words.iter().all(|(code, (text, w))| {
            *w > 0 && rx!(r"^[a-z]{4,96}$").is_match(code) && rx!(r"^[㐀-鿿]{2,16}$").is_match(text)
        })
}

pub struct Lexicon {
    pub(super) index: rank::Index,
    pub model: Option<rank::Model>,
    pub supplement: Supplement,
    collocations: HashMap<String, HashMap<String, u8>>,
    pub version: u32,
    groups: Vec<Group>,
    names: HashMap<String, (usize, usize)>,
    aliases: HashMap<String, (usize, usize)>,
    phrases: HashMap<String, String>,
}

pub fn parse(bytes: &[u8], version: u32) -> Result<Lexicon, String> {
    let data = decode(bytes)?;
    if data.version != version {
        return Err(INVALID.into());
    }
    Ok(data)
}

fn decode(bytes: &[u8]) -> Result<Lexicon, String> {
    if bytes.len() > MAX_BYTES {
        return Err(INVALID.into());
    }
    let pack: Pack = serde_json::from_slice(bytes).map_err(|_| INVALID)?;
    if pack.version == 0
        || !valid_supplement(&pack.supplement)
        || pack.sources.iter().any(|s| !s.valid())
        || (!pack.dictionary.is_empty() || !pack.supplement.is_empty()) && pack.sources.is_empty()
        || pack.model.as_ref().is_some_and(|m| !m.valid())
        || pack.collocations.iter().any(|(k, v)| {
            !rx!(r"^[a-zA-Z]{2,32}$").is_match(k)
                || v.len() > 64
                || v.iter()
                    .any(|(cue, n)| *n == 0 || !rx!(r"^[㐀-鿿]{2,16}$").is_match(cue))
        })
        || pack.groups.len() > 256
        || pack.groups.is_empty() && pack.phrases.is_empty()
        || pack.phrases.iter().any(|(key, text)| {
            !rx!(r"^[a-z]{4,96}$").is_match(key) || !rx!(r"^[㐀-鿿]{2,16}$").is_match(text)
        })
    {
        return Err(INVALID.into());
    }
    let mut names = HashMap::new();
    let mut aliases = HashMap::new();
    let mut groups = pack.groups;
    for (g, group) in groups.iter_mut().enumerate() {
        if !(1..=64).contains(&group.names.len()) || !(1..=32).contains(&group.cues.len()) {
            return Err(INVALID.into());
        }
        for cue in &mut group.cues {
            if !rx!(r"^(?:[a-zA-Z㐀-鿿]{2,16}|[a-zA-Z]{2,8} [a-zA-Z]{2,8})$").is_match(cue) {
                return Err(INVALID.into());
            }
            cue.make_ascii_lowercase();
        }
        for (i, name) in group.names.iter().enumerate() {
            if !rx!(r"^[A-Za-z]{2,32}$").is_match(name)
                || terms::known(name).is_some_and(|n| n != name)
                || names.insert(name.to_ascii_lowercase(), (g, i)).is_some()
            {
                return Err(INVALID.into());
            }
        }
        for (alias, target) in group.aliases.drain() {
            let i = group
                .names
                .iter()
                .position(|n| *n == target)
                .ok_or(INVALID)?;
            let key = alias.replace(' ', "").to_ascii_lowercase();
            if !(4..=32).contains(&key.len())
                || !rx!(r"^[a-zA-Z]+(?: [a-zA-Z]+)?$").is_match(&alias)
                || terms::known(&key).is_some()
                || aliases.insert(key, (g, i)).is_some()
            {
                return Err(INVALID.into());
            }
        }
    }
    if aliases.keys().any(|key| names.contains_key(key)) {
        return Err(INVALID.into());
    }
    Ok(Lexicon {
        version: pack.version,
        model: pack.model,
        supplement: pack.supplement,
        collocations: pack.collocations,
        index: rank::Index::build(pack.dictionary).ok_or(INVALID)?,
        groups,
        names,
        aliases,
        phrases: pack.phrases,
    })
}

impl Lexicon {
    fn name(&self, (g, i): (usize, usize)) -> &str {
        &self.groups[g].names[i]
    }

    pub fn canonical(&self, word: &str) -> Option<&str> {
        terms::known(word).or_else(|| {
            self.names
                .get(&word.to_ascii_lowercase())
                .map(|&id| self.name(id))
        })
    }

    pub(crate) fn vocabulary(&self) -> impl Iterator<Item = &str> {
        terms::TECH.split_whitespace().chain(
            self.groups
                .iter()
                .flat_map(|g| &g.names)
                .map(String::as_str)
                .filter(|s| terms::known(s).is_none()),
        )
    }

    pub fn lookup(&self, lower: &str) -> Option<(&str, u8)> {
        self.index.word(lower)
    }

    pub(super) fn affinity(&self, name: &str, left: &str, right: &str) -> u8 {
        self.collocations
            .get(name)
            .into_iter()
            .flatten()
            .filter(|(k, _)| left.contains(*k) || right.contains(*k))
            .map(|(_, n)| *n)
            .max()
            .unwrap_or(0)
    }

    pub(crate) fn hotwords(&self, hints: &mut String, context: &str) {
        let text = context.to_ascii_lowercase();
        let mut candidates = vec![];
        for group in &self.groups {
            let cue = group.cues.iter().any(|c| text.contains(c));
            for name in &group.names {
                let score = if text.contains(&name.to_ascii_lowercase()) {
                    512
                } else if terms::english()
                    .find_iter(&text)
                    .any(|m| terms::near(m.as_str(), name) || self.alias(m.as_str()) == Some(name))
                {
                    256
                } else {
                    u16::from(self.affinity(name, &text, "")) + u16::from(cue)
                };
                if score > 0 {
                    candidates.push((std::cmp::Reverse(score), name));
                }
            }
        }
        candidates.sort();
        for (_, word) in candidates {
            if hints.split(',').count() >= 8 || hints.len() + word.len() + 1 >= 128 {
                break;
            }
            if hints.split(',').any(|s| s.eq_ignore_ascii_case(word)) {
                continue;
            }
            if !hints.is_empty() {
                hints.push(',')
            }
            hints.push_str(word);
        }
    }

    pub fn phrases(&self) -> &HashMap<String, String> {
        &self.phrases
    }

    pub(crate) fn phrase(&self, hint: &str) -> Option<&str> {
        self.phrases.get(hint).map(String::as_str)
    }

    pub(crate) fn alias(&self, lower: &str) -> Option<&str> {
        self.aliases.get(lower).map(|&id| self.name(id))
    }

    pub(super) fn infer(&self, lower: &str, left: &str, right: &str) -> Option<&str> {
        let hit = |s: &str, c: &str| {
            if c.is_ascii() {
                s.match_indices(c).any(|(i, _)| {
                    let letter = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
                    !s[..i].ends_with(letter) && !s[i + c.len()..].starts_with(letter)
                })
            } else {
                s.contains(c)
            }
        };
        let active = |group: &Group| group.cues.iter().any(|c| hit(left, c) || hit(right, c));
        if let Some(&id) = self.names.get(lower).or_else(|| self.aliases.get(lower)) {
            return (active(&self.groups[id.0]) || self.affinity(self.name(id), left, right) > 0)
                .then(|| self.name(id));
        }
        if lower.len() < 4 || terms::known(lower).is_some() || terms::established(lower) {
            return None;
        }
        let mut best = None;
        let mut highest = 0;
        for name in self.groups.iter().flat_map(|g| {
            let enabled = active(g);
            g.names
                .iter()
                .filter(move |n| enabled || self.affinity(n, left, right) > 0)
        }) {
            let base = terms::similarity(lower, name);
            if base == 0 {
                continue;
            }
            let score = u16::from(base) * 256 + u16::from(self.affinity(name, left, right));
            if score > highest {
                highest = score;
                best = Some(name.as_str());
            } else if score == highest {
                best = None;
            }
        }
        best
    }
}

static BASE: LazyLock<Arc<Lexicon>> = LazyLock::new(|| Arc::new(parse(BUNDLED, 2).unwrap()));

fn disk() -> Option<Arc<Lexicon>> {
    let file = File::open(config::data().join(FILE)).ok()?;
    let mut bytes = Vec::new();
    file.take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    let pack = decode(&bytes).ok()?;
    (pack.version > BASE.version).then(|| Arc::new(pack))
}

struct Cache {
    checked: Instant,
    stamp: Option<(u64, i64, i64)>,
    data: Arc<Lexicon>,
}
static CACHE: Mutex<Option<Cache>> = Mutex::new(None);

pub fn current() -> Arc<Lexicon> {
    let mut cache = CACHE.lock().unwrap();
    if let Some(c) = &*cache
        && c.checked.elapsed().as_millis() < 750
    {
        return c.data.clone();
    }
    let stamp = fs::metadata(config::data().join(FILE))
        .ok()
        .map(|m| (m.ino(), m.mtime(), m.mtime_nsec()));
    if let Some(c) = &mut *cache
        && stamp == c.stamp
    {
        c.checked = Instant::now();
        return c.data.clone();
    }
    if let Some(c) = &mut *cache {
        c.checked = Instant::now();
        c.stamp = stamp;
        std::thread::spawn(move || {
            let data = disk().unwrap_or_else(|| BASE.clone());
            if let Some(c) = CACHE.lock().unwrap().as_mut()
                && c.stamp == stamp
            {
                c.data = data;
            }
        });
        return c.data.clone();
    }
    let data = disk().unwrap_or_else(|| BASE.clone());
    *cache = Some(Cache {
        checked: Instant::now(),
        stamp,
        data: data.clone(),
    });
    data
}

pub fn install(bytes: &[u8], version: u32) -> Result<bool, String> {
    let new = Arc::new(parse(bytes, version)?);
    let _lock = config::lock().map_err(|e| e.to_string())?;
    if version <= disk().unwrap_or_else(|| BASE.clone()).version {
        CACHE.lock().unwrap().take();
        return Ok(false);
    }
    let dir = config::data();
    let mut tmp = NamedTempFile::new_in(&dir).map_err(|e| e.to_string())?;
    tmp.write_all(bytes)
        .and_then(|_| tmp.as_file().sync_all())
        .map_err(|e| e.to_string())?;
    tmp.persist(dir.join(FILE)).map_err(|e| e.to_string())?;
    let stamp = fs::metadata(dir.join(FILE))
        .ok()
        .map(|m| (m.ino(), m.mtime(), m.mtime_nsec()));
    *CACHE.lock().unwrap() = Some(Cache {
        checked: Instant::now(),
        stamp,
        data: new,
    });

    Ok(true)
}
