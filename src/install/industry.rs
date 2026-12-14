use super::{lexicon::ROOT, reminder, update};
use crate::text::table::Table;
use crate::{
    config::{self, Settings},
    text::lexicon::{MAX_BYTES, Source, Supplement, valid_supplement},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    fs::{self, File},
    io::Write,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};
use tempfile::NamedTempFile;

type Result<T> = std::result::Result<T, String>;
const INVALID: &str = "行业词库校验失败";
const CATALOG: &str = "catalog.json";
const CHECK: &str = "industry-v2-check.json";
const LIMIT: usize = 64 * 1024;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Item {
    pub id: String,
    pub name: String,
    pub version: u32,
    pub count: usize,
    pub size: usize,
    sha256: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Local {
    pub info: Item,
    pub enabled: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pack {
    version: u32,
    supplement: Supplement,
    sources: Vec<Source>,
}

fn directory() -> PathBuf {
    config::data().join("industry")
}

fn state() -> PathBuf {
    directory().join("installed.json")
}

fn catalog() -> PathBuf {
    reminder::cache("industry.json")
}

fn read(path: &Path, limit: usize) -> Result<Vec<u8>> {
    let file = File::open(path).map_err(|_| "无法读取行业词库")?;
    update::bounded(file, limit as u64).map_err(|_| INVALID.into())
}

impl Item {
    fn valid(&self) -> bool {
        (3..=16).contains(&self.id.len())
            && self.id.bytes().all(|c| c.is_ascii_lowercase())
            && (1..=20).contains(&self.name.chars().count())
            && self.name.chars().all(char::is_alphanumeric)
            && self.version > 0
            && (1..=30000).contains(&self.count)
            && (1..=MAX_BYTES).contains(&self.size)
            && self.sha256.len() == 64
            && self.sha256.bytes().all(|c| c.is_ascii_hexdigit())
    }

    fn path(&self) -> PathBuf {
        directory().join(format!("{}-{}.json", self.id, self.version))
    }

    fn remote(&self) -> String {
        format!("{}/{}.json", self.id, self.version)
    }

    fn compatible_with(&self, installed: &Self) -> bool {
        self.version > installed.version
            || self.version == installed.version && self.sha256 == installed.sha256
    }

    fn matches(&self, bytes: &[u8]) -> bool {
        bytes.len() == self.size
            && glib::compute_checksum_for_data(glib::ChecksumType::Sha256, bytes)
                .is_some_and(|digest| digest.eq_ignore_ascii_case(&self.sha256))
    }

    fn intact(&self) -> bool {
        read(&self.path(), self.size).is_ok_and(|bytes| self.matches(&bytes))
    }

    fn decode(&self, bytes: &[u8]) -> Result<Table> {
        if !self.matches(bytes) {
            return Err(INVALID.into());
        }
        let pack: Pack = serde_json::from_slice(bytes).map_err(|_| INVALID)?;
        if pack.version != self.version
            || pack.sources.is_empty()
            || !pack.sources.iter().all(Source::valid)
            || pack.supplement.len() != self.count
            || !valid_supplement(&pack.supplement)
        {
            return Err(INVALID.into());
        }
        let mut words = Table::default();
        for (code, (word, weight)) in pack.supplement {
            words.push(&code, &word, weight);
        }
        words.index();
        Ok(words)
    }
}

fn parse(bytes: &[u8]) -> Result<Vec<Item>> {
    let list: Vec<Item> = serde_json::from_slice(bytes).map_err(|_| INVALID)?;
    let mut seen = HashSet::new();
    if !(1..=32).contains(&list.len())
        || list
            .iter()
            .any(|item| !item.valid() || !seen.insert(&item.id))
    {
        return Err(INVALID.into());
    }
    Ok(list)
}

type Installed = BTreeMap<String, Local>;

fn installed() -> Result<Installed> {
    let packs: Installed = config::read(&state()).map_err(|_| INVALID)?;
    if packs.len() > 32
        || packs
            .iter()
            .any(|(id, p)| id != &p.info.id || !p.info.valid())
    {
        return Err(INVALID.into());
    }
    Ok(packs)
}

pub(crate) struct Listing {
    pub info: Item,
    pub saved: Option<Local>,
    pub broken: bool,
}

pub(crate) fn list() -> Result<Vec<Listing>> {
    let mut local = installed()?;
    let row = |info, saved: Option<Local>| Listing {
        broken: saved.as_ref().is_some_and(|p| !p.info.intact()),
        info,
        saved,
    };
    let entries = read(&catalog(), LIMIT)
        .and_then(|bytes| parse(&bytes))
        .unwrap_or_default();
    let mut rows: Vec<_> = entries
        .into_iter()
        .map(|info| {
            let saved = local.remove(&info.id);
            row(info, saved)
        })
        .collect();
    rows.extend(local.into_values().map(|p| row(p.info.clone(), Some(p))));
    Ok(rows)
}

fn persist(packs: &Installed, ready: Option<(String, Table)>) -> Result<()> {
    config::write(&state(), packs).map_err(|_| "无法保存行业词库")?;
    let mut cache = CACHE.lock().unwrap();
    if cache.checked.is_some() {
        cache.words.extend(ready);
        cache.reload(stamp(), packs);
    }
    Ok(())
}

pub(crate) fn configure(id: &str, enabled: Option<bool>) -> Result<()> {
    let _guard = config::lock().map_err(|e| e.to_string())?;
    let mut packs = installed()?;
    let local = packs.get_mut(id).ok_or("词库已移除")?;
    if let Some(on) = enabled {
        let ready = if on {
            let info = &local.info;
            Some((
                info.sha256.clone(),
                info.decode(&read(&info.path(), info.size)?)?,
            ))
        } else {
            None
        };
        local.enabled = on;
        persist(&packs, ready)
    } else {
        let path = local.info.path();
        packs.remove(id);
        persist(&packs, None)?;
        if let Err(err) = fs::remove_file(path)
            && err.kind() != std::io::ErrorKind::NotFound
        {
            return Err("已停用，文件移除失败".into());
        }
        Ok(())
    }
}

fn store(item: Item, bytes: &[u8], automatic: bool) -> Result<bool> {
    let words = item.decode(bytes)?;
    let _guard = config::lock().map_err(|e| e.to_string())?;
    let mut packs = installed()?;
    let old = packs.get(&item.id);
    let enabled = old.is_none_or(|p| p.enabled);
    if automatic && (old.is_none() || !enabled || !Settings::load().check_updates) {
        return Ok(false);
    }
    if old.is_some_and(|p| !item.compatible_with(&p.info)) || old.is_none() && packs.len() >= 32 {
        return Err(INVALID.into());
    }
    let retired = old
        .filter(|p| p.info.version < item.version)
        .map(|p| p.info.path());
    let save = || -> std::io::Result<()> {
        fs::create_dir_all(directory())?;
        let mut tmp = NamedTempFile::new_in(directory())?;
        tmp.write_all(bytes)?;
        tmp.as_file().sync_all()?;
        tmp.persist(item.path())?;
        Ok(())
    };
    save().map_err(|_| "无法保存行业词库")?;
    let ready = enabled.then(|| (item.sha256.clone(), words));
    packs.insert(
        item.id.clone(),
        Local {
            info: item,
            enabled,
        },
    );
    persist(&packs, ready)?;
    if let Some(path) = retired {
        let _ = fs::remove_file(path);
    }
    Ok(true)
}

pub fn install(dir: &Path, id: &str) -> Result<()> {
    let info = parse(&read(&dir.join(CATALOG), LIMIT)?)?
        .into_iter()
        .find(|p| p.id == id)
        .ok_or("未找到行业词库")?;
    let bytes = read(&dir.join(info.remote()), info.size)?;
    store(info, &bytes, false)?;
    Ok(())
}

fn fetch(path: &str, limit: usize) -> Result<Vec<u8>> {
    update::fetch(&format!("{ROOT}/industry/{path}"), limit as u64, "60")
}

pub(crate) fn refresh() -> Result<Vec<Item>> {
    refresh_from(fetch)
}

fn refresh_from(get: impl Fn(&str, usize) -> Result<Vec<u8>>) -> Result<Vec<Item>> {
    let entries = parse(&get(CATALOG, LIMIT)?)?;
    config::write(&catalog(), &entries).map_err(|_| "无法保存词库目录")?;
    Ok(entries)
}

pub(crate) fn download(item: Item) -> Result<()> {
    let bytes = fetch(&item.remote(), item.size)?;
    store(item, &bytes, false)?;
    Ok(())
}

pub(crate) fn schedule() {
    if state().is_file() && reminder::stale(CHECK) {
        gio::spawn_blocking(|| {
            if installed().is_ok_and(|packs| packs.values().any(|p| p.enabled)) && claim() {
                let _ = sync();
            }
        });
    }
}

fn claim() -> bool {
    let Ok(_guard) = config::lock() else {
        return false;
    };
    let path = reminder::cache("industry-v2-attempt.json");
    let recent = fs::metadata(&path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age < Duration::from_secs(3600));
    !recent && config::write(&path, &true).is_ok()
}

pub fn sync() -> Result<usize> {
    sync_from(fetch)
}

fn sync_from(get: impl Fn(&str, usize) -> Result<Vec<u8>>) -> Result<usize> {
    let subscribed = installed()?;
    if !subscribed.values().any(|p| p.enabled) || !Settings::load().check_updates {
        return Ok(0);
    }
    let mut changed = Ok(0);
    for item in refresh_from(&get)? {
        let Some(local) = subscribed.get(&item.id).filter(|p| p.enabled) else {
            continue;
        };
        if !item.compatible_with(&local.info) {
            changed = Err(INVALID.into());
            continue;
        }
        if (item.version > local.info.version || !local.info.intact())
            && Settings::load().check_updates
            && installed()?.get(&item.id).is_some_and(|p| p.enabled)
        {
            match get(&item.remote(), item.size).and_then(|bytes| store(item, &bytes, true)) {
                Ok(saved) => changed = changed.map(|n| n + usize::from(saved)),
                Err(error) => changed = Err(error),
            }
        }
    }
    let changed = changed?;
    if Settings::load().check_updates {
        config::write(&reminder::cache(CHECK), &changed).map_err(|_| "无法保存行业词库检查记录")?;
    }
    Ok(changed)
}

type Stamp = (u64, i64, i64);
fn stamp() -> Option<Stamp> {
    fs::metadata(state())
        .ok()
        .map(|m| (m.ino(), m.mtime(), m.mtime_nsec()))
}

type Packs = BTreeMap<String, Table>;
#[derive(Default)]
struct Cache {
    checked: Option<Instant>,
    stamp: Option<Stamp>,
    words: Packs,
}

static CACHE: LazyLock<Mutex<Cache>> = LazyLock::new(Mutex::default);

impl Cache {
    fn update(&mut self) {
        if self.checked.is_some_and(|t| t.elapsed().as_millis() < 750) {
            return;
        }
        let now = stamp();
        if self.stamp == now {
            self.checked = Some(Instant::now());
        } else {
            self.reload(now, &installed().unwrap_or_default());
        }
    }

    fn reload(&mut self, stamp: Option<Stamp>, packs: &Installed) {
        let cold = self.checked.replace(Instant::now()).is_none();
        self.stamp = stamp;
        let mut old = std::mem::take(&mut self.words);
        let mut missing = Vec::new();
        for item in packs.values().filter(|p| p.enabled).map(|p| &p.info) {
            if let Some(words) = old.remove(&item.sha256) {
                self.words.insert(item.sha256.clone(), words);
            } else if !self.words.contains_key(&item.sha256) {
                missing.push(item.clone());
            }
        }
        if missing.is_empty() {
            return;
        }
        let load = move || {
            missing
                .into_iter()
                .filter_map(|item| {
                    let bytes = read(&item.path(), item.size).ok()?;
                    let data = item.decode(&bytes).ok()?;
                    Some((item.sha256, data))
                })
                .collect::<Packs>()
        };
        if cold {
            self.words.extend(load());
        } else {
            gio::spawn_blocking(move || {
                let next = load();
                let mut cache = CACHE.lock().unwrap();
                if cache.stamp == stamp {
                    cache.words.extend(next);
                }
            });
        }
    }
}

pub fn warmup() {
    CACHE.lock().unwrap().update();
}

pub fn lookup(code: &str) -> Vec<(String, u8)> {
    if !(4..=96).contains(&code.len()) {
        return vec![];
    }
    let mut cache = CACHE.lock().unwrap();
    cache.update();
    let mut result = Vec::new();
    for (name, w) in cache.words.values().filter_map(|set| set.get(code)) {
        if let Some((_, score)) = result.iter_mut().find(|(word, _)| word == name) {
            *score = w.max(*score);
        } else {
            result.push((name.to_owned(), w));
        }
    }
    result.sort_unstable_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    result.truncate(3);
    result
}

pub(crate) fn embedded(hint: &str, n: usize) -> Option<(usize, String)> {
    let mut cache = CACHE.lock().unwrap();
    cache.update();
    find_term(&cache.words, hint, n)
}

pub(crate) fn loses_match(hint: &str, base: &str, next: &str) -> bool {
    let mut cache = CACHE.lock().unwrap();
    cache.update();
    loses(&cache.words, hint, base, next)
}

fn loses(packs: &Packs, hint: &str, base: &str, next: &str) -> bool {
    if packs.is_empty() {
        return false;
    }
    let sounds: Vec<_> = hint.split_whitespace().collect();
    let chars: Vec<_> = base.chars().zip(next.chars()).collect();
    if chars.len() != sounds.len() {
        return true;
    }
    let mut code = String::with_capacity(hint.len());
    for (start, _) in sounds.iter().enumerate() {
        code.clear();
        for (i, sound) in sounds[start..].iter().enumerate() {
            code.push_str(sound);
            if i < 2 {
                continue;
            }
            let span = &chars[start..=start + i];
            if span.iter().all(|(a, b)| a == b) {
                continue;
            }
            if packs
                .values()
                .filter_map(|p| p.get(&code))
                .any(|(word, _)| {
                    word.chars().count() == span.len()
                        && span
                            .iter()
                            .zip(word.chars())
                            .any(|(&(a, b), t)| a == t && b != t)
                })
            {
                return true;
            }
        }
    }
    false
}

fn find_term(packs: &Packs, hint: &str, n: usize) -> Option<(usize, String)> {
    if packs.is_empty() {
        return None;
    }
    let sounds: Vec<_> = hint.split_whitespace().collect();
    if sounds.len() != n {
        return None;
    }
    let mut code = String::with_capacity(hint.len());
    for width in (3..n.min(9)).rev() {
        let mut hit = None;
        for (pos, part) in sounds.windows(width).enumerate() {
            code.clear();
            code.extend(part.iter().copied());
            let mut terms = packs
                .values()
                .filter_map(|pack| pack.get(&code))
                .map(|(word, _)| word)
                .filter(|word| word.chars().count() == width);
            let Some(word) = terms.next() else { continue };
            if hit.is_some() || terms.any(|other| other != word) {
                return None;
            }
            hit = Some((pos, word));
        }
        if let Some((pos, word)) = hit {
            return Some((pos, word.to_owned()));
        }
    }
    None
}

#[cfg(test)]
mod tests;
