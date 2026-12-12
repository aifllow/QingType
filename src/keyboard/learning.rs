use super::{Mode, Part, Reading, han, pinyin, tail};
use crate::text::sensitive;
use blake2::{Blake2b, Digest, digest::consts::U16};
use rusqlite::{Connection, OpenFlags, params, types::Value};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File, OpenOptions},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const WORD: usize = 8;
const PHRASE: usize = 48;
const MAX: usize = 2048;
const MAX_WEIGHT: f64 = 8.;
const LOCAL: [u8; 17] = [0; 17];
const FILES: [&str; 3] = [
    "choices.json",
    "choices.json.sqlite3",
    "choices.json.sqlite3-wal",
];
type Key = [u8; 16];
type Stamp = [Option<(u64, SystemTime)>; FILES.len()];

type StorageResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn initialized(db: &Connection) -> rusqlite::Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='choices')",
        [],
        |row| row.get(0),
    )
}

fn checkpoint(db: &Connection) -> StorageResult {
    let busy: i32 = db.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| row.get(0))?;
    if busy != 0 {
        return Err("词库正被占用，请关闭其他实例后重试清除".into());
    }
    Ok(())
}

pub fn clear_learning() -> Result<(), String> {
    clear_at(&crate::config::data()).map_err(|e| e.to_string())
}

pub(super) fn clear_at(path: &Path) -> StorageResult {
    if !path.try_exists()? {
        return Ok(());
    }
    let lock = File::open(path)?;
    lock.lock()?;
    let legacy = path.join(FILES[0]);
    if legacy.try_exists()? {
        fs::remove_file(legacy)?;
    }
    let file = path.join(FILES[1]);
    if file.try_exists()? {
        let db = Connection::open_with_flags(file, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        db.busy_timeout(Duration::from_millis(250))?;
        if initialized(&db)? {
            db.execute_batch("PRAGMA secure_delete=ON; DELETE FROM choices;")?;
        }
        checkpoint(&db)?;
    }
    Ok(())
}

pub fn learned_count() -> usize {
    Memory::new(&crate::config::data()).count()
}

pub(crate) fn pending_checkpoint() -> bool {
    crate::config::data()
        .join(FILES[2])
        .metadata()
        .is_ok_and(|meta| meta.len() > 0)
}

fn digest(parts: &[&[u8]]) -> Key {
    let mut hash = Blake2b::<U16>::new();
    for part in parts {
        hash.update(part);
    }
    hash.finalize().into()
}

fn key(raw: &str, context: &str) -> Key {
    digest(&[b"w", context.as_bytes(), b":", raw.as_bytes()])
}

fn fragment(raw: &str, recipe: &[u8], i: usize) -> Key {
    digest(&[raw.as_bytes(), recipe, &[i as u8]])
}

fn owner(k: Key, value: &Value) -> Vec<u8> {
    let bytes = match value {
        Value::Text(s) => s.as_bytes(),
        Value::Blob(b) => b,
        _ => &[],
    };
    let mut id = vec![0];
    id.extend(digest(&[&k, bytes]));
    id
}

fn linked(value: &Value) -> Option<&[u8]> {
    match value {
        Value::Blob(b) if b.first() == Some(&0) => b.get(..17),
        _ => None,
    }
}

fn day() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
        / 86400
}

fn valid(code: &str, text: &str) -> bool {
    let n = text.chars().count();
    code.len() < 7 * PHRASE
        && n <= PHRASE
        && han(text)
        && !sensitive(text)
        && code
            .split('\'')
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_lowercase()))
        && (n..=6 * n).contains(&code.bytes().filter(|&c| c != b'\'').count())
}

fn canonical(raw: &str, hint: &str) -> String {
    let sounds: Vec<_> = hint.split_whitespace().collect();
    if sounds.len() >= 2
        && sounds.iter().all(|p| p.len() <= 6 && !pinyin::initial(p))
        && (sounds.concat() == raw.replace('\'', "") || raw.len() == 2 * sounds.len())
    {
        sounds.join("'")
    } else {
        raw.to_owned()
    }
}

fn correction(code: &str, original: &str, text: &str) -> Option<(Key, String)> {
    let chars: Vec<_> = text.chars().collect();
    let sounds: Vec<_> = code.split('\'').collect();
    if chars.len() < 4
        || !han(original)
        || sensitive(original)
        || original.chars().count() != chars.len()
        || sounds.len() != chars.len()
        || super::protected(original) != super::protected(text)
    {
        return None;
    }
    let edits: Vec<_> = original
        .chars()
        .enumerate()
        .filter_map(|(i, c)| (c != chars[i]).then_some(i))
        .collect();
    let mut start = *edits.first()?;
    let mut end = edits.last()? + 1;
    if end - start != edits.len() || edits.len() > 4 {
        return None;
    }
    if edits.len() == 1 {
        if end < chars.len() {
            end += 1;
        } else {
            start -= 1;
        }
    }
    if start < 2 {
        return None;
    }
    let before = chars[start - 2..start].iter().collect::<String>();
    Some((
        key(&sounds[start..end].join("'"), &before),
        chars[start..end].iter().collect(),
    ))
}

struct Entry {
    value: Value,
    weight: f64,
    day: u64,
}

impl Entry {
    fn score(&self, today: u64) -> f64 {
        self.weight * (-(today.saturating_sub(self.day) as f64) / 30.).exp2()
    }

    fn word(&self) -> Option<&str> {
        match &self.value {
            Value::Text(s) => Some(s),
            Value::Blob(b) if linked(&self.value).is_some() => std::str::from_utf8(&b[17..]).ok(),
            _ => None,
        }
    }

    fn valid(&self) -> bool {
        if !(self.weight > 0. && self.weight <= MAX_WEIGHT) {
            return false;
        }
        if let Some(word) = self.word() {
            let size = if linked(&self.value).is_some() {
                2..=4
            } else {
                1..=WORD
            };
            return size.contains(&word.chars().count()) && han(word) && !sensitive(word);
        }
        matches!(&self.value, Value::Blob(b) if b.len()<=PHRASE*9 && !b.is_empty() && b.len()%9==0 && b[0]!=0)
    }
}

#[derive(Default)]
pub(super) struct Memory {
    path: PathBuf,
    writer: Option<Connection>,
    legacy: HashMap<String, String>,
    rows: HashMap<Key, Vec<Entry>>,
    lengths: HashSet<usize>,
    stamp: Option<Stamp>,
    dirty: HashSet<Key>,
    challenge: Option<(Vec<u8>, Instant)>,
}

impl Memory {
    pub fn new(path: &Path) -> Self {
        let mut memory = Self {
            path: path.to_owned(),
            ..Self::default()
        };
        memory.reload();
        memory
    }

    fn count(&self) -> usize {
        self.legacy.len() + self.rows.values().map(Vec::len).sum::<usize>()
    }

    pub fn break_context(&mut self) {
        self.challenge = None;
    }

    fn signature(&self) -> Stamp {
        FILES.map(|name| {
            let meta = self.path.join(name).metadata().ok()?;
            Some((meta.ino(), meta.modified().ok()?))
        })
    }

    pub fn reload(&mut self) {
        let stamp = self.signature();
        if self.stamp == Some(stamp) {
            return;
        }
        self.writer = None;
        self.break_context();
        self.dirty.clear();
        self.rows.clear();
        self.lengths.clear();
        self.legacy.clear();
        self.stamp = None;
        let lock = match File::open(&self.path) {
            Ok(lock) if lock.try_lock_shared().is_ok() => lock,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                self.stamp = Some(stamp);
                return;
            }
            _ => return,
        };
        self.legacy = fs::read(self.path.join(FILES[0]))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let mut n = 0;
        self.legacy.retain(|k, v| {
            n += 1;
            n <= 1000 && v.chars().count() <= WORD && valid(k, v)
        });
        if self.path.join(FILES[1]).exists() && self.read_db().is_err() {
            return;
        }
        self.prune_links();
        self.stamp = Some(self.signature());
        drop(lock);
    }

    fn read_db(&mut self) -> rusqlite::Result<()> {
        let db = Connection::open_with_flags(
            self.path.join(FILES[1]),
            OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?;
        db.busy_timeout(Duration::from_millis(30))?;
        if !initialized(&db)? {
            return Ok(());
        }
        let mut statement = db.prepare("SELECT k,v,weight,day FROM choices LIMIT ?")?;
        let rows = statement.query_map([MAX], |r| {
            Ok((
                r.get::<_, Key>(0)?,
                Entry {
                    value: r.get(1)?,
                    weight: r.get(2)?,
                    day: r.get(3)?,
                },
            ))
        })?;
        for (k, entry) in rows.flatten().filter(|(_, e)| e.valid()) {
            if let Some(s) = entry.word() {
                self.lengths.insert(s.chars().count());
            }
            self.rows.entry(k).or_default().push(entry);
        }
        Ok(())
    }

    fn save(&mut self, forget: Option<(&str, &str)>) -> bool {
        let legacy = forget.and_then(|(raw, text)| {
            self.legacy
                .get(raw)
                .is_some_and(|v| v == text)
                .then_some(raw)
        });
        if self.dirty.is_empty() && legacy.is_none() {
            return false;
        }
        if self.count() > MAX {
            let today = day();
            let mut scores: Vec<_> = self
                .rows
                .iter()
                .filter(|(k, _)| !self.dirty.contains(*k))
                .map(|(k, r)| (*k, r.iter().map(|e| e.score(today)).fold(0., f64::max)))
                .collect();
            scores.sort_unstable_by(|a, b| a.1.total_cmp(&b.1));
            for (k, _) in scores.into_iter().take(self.count() - MAX + MAX / 16) {
                self.remove(k);
            }
        }
        self.prune_links();
        if self.persist(forget.is_some(), legacy).is_err() {
            self.stamp = None;
            self.reload();
            return false;
        }
        self.dirty.clear();
        true
    }

    fn persist(&mut self, purge: bool, legacy: Option<&str>) -> StorageResult {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&self.path)?;
        let lock = File::open(&self.path)?;
        lock.try_lock()?;
        if self.stamp != Some(self.signature()) {
            return Err("选词已更改".into());
        }
        if !self.dirty.is_empty() {
            self.write_db(purge)?;
        }
        if let Some(raw) = legacy {
            let path = self.path.join(FILES[0]);
            self.legacy.remove(raw);
            if self.legacy.is_empty() {
                fs::remove_file(path)?;
            } else {
                let file = tempfile::NamedTempFile::new_in(&self.path)?;
                serde_json::to_writer(&file, &self.legacy)?;
                file.persist(path)?;
            }
        }
        self.stamp = Some(self.signature());
        Ok(())
    }

    fn write_db(&mut self, purge: bool) -> StorageResult {
        let opening = self.writer.is_none();
        if opening {
            self.writer = Some(self.open_writer()?);
        }
        let db = self.writer.as_mut().unwrap();
        let tx = db.transaction()?;
        if opening {
            tx.execute_batch(
                "CREATE TABLE IF NOT EXISTS choices(
                k BLOB NOT NULL, v NOT NULL, weight REAL NOT NULL, day INTEGER NOT NULL,
                PRIMARY KEY(k,v)) WITHOUT ROWID;",
            )?;
        }
        for k in &self.dirty {
            tx.execute("DELETE FROM choices WHERE k=?", [k])?;
            for row in self.rows.get(k).into_iter().flatten() {
                tx.execute(
                    "INSERT INTO choices VALUES (?,?,?,?)",
                    params![k, row.value, row.weight, row.day],
                )?;
            }
        }
        tx.commit()?;
        if purge {
            checkpoint(db)?;
        }
        Ok(())
    }

    fn open_writer(&self) -> StorageResult<Connection> {
        let path = self.path.join(FILES[1]);
        if !path.exists() {
            OpenOptions::new()
                .create_new(true)
                .write(true)
                .mode(0o600)
                .open(&path)?;
        }
        let db = Connection::open(path)?;
        db.busy_timeout(Duration::from_millis(30))?;
        db.execute_batch(
            "PRAGMA journal_mode=WAL;
            PRAGMA synchronous=FULL;
            PRAGMA secure_delete=ON;
            PRAGMA journal_size_limit=0;
            PRAGMA wal_autocheckpoint=64;",
        )?;
        Ok(db)
    }

    fn resolve(&self, raw: &str, prefix: &str, entry: &Entry) -> Option<String> {
        if let Some(s) = entry.word() {
            return Some(s.to_owned());
        }
        let Value::Blob(recipe) = &entry.value else {
            return None;
        };
        let mut rest = raw;
        let mut text = String::new();
        for (index, token) in recipe.as_chunks::<9>().0.iter().enumerate() {
            let (keys, next) = rest.split_at_checked((token[0] & 127) as usize)?;
            rest = next;
            let keys = keys.trim_end_matches('\'');
            let k = if token[0] & 128 != 0 {
                fragment(raw, recipe, index)
            } else {
                key(
                    keys,
                    if text.is_empty() {
                        prefix
                    } else {
                        tail(&text, 2)
                    },
                )
            };
            let word = self
                .rows
                .get(&k)?
                .iter()
                .find_map(|entry| match &entry.value {
                    Value::Text(v) if key(keys, v)[..8] == token[1..] => Some(v.as_str()),
                    _ => None,
                })?;
            text.push_str(word);
        }
        (rest.is_empty() && text.chars().count() <= PHRASE && !sensitive(&text)).then_some(text)
    }

    fn hits(&self, raw: &str, prefix: &str, spelling: &str) -> Vec<(String, f64, bool)> {
        let mut matches = Vec::new();
        let today = day();
        for context in [tail(prefix, 2), ""]
            .into_iter()
            .take(1 + usize::from(!prefix.is_empty()))
        {
            for code in [spelling, raw]
                .into_iter()
                .take(1 + usize::from(spelling != raw))
            {
                let Some(entries) = self.rows.get(&key(code, context)) else {
                    continue;
                };
                let start = matches.len();
                for entry in entries {
                    let score = entry.score(today);
                    if score >= 0.10
                        && let Some(text) = self.resolve(code, context, entry)
                    {
                        matches.push((text, score, !context.is_empty()));
                    }
                }
                matches[start..].sort_by(|a, b| b.1.total_cmp(&a.1));
            }
        }
        matches
    }

    pub fn lookup(&self, raw: &str, prefix: &str, hint: &str) -> Vec<String> {
        if raw.len() >= 7 * PHRASE {
            return vec![];
        }
        let mut matches = Vec::new();
        if !self.rows.is_empty() {
            for (text, strength, contextual) in self.hits(raw, prefix, &canonical(raw, hint)) {
                if !hint.is_empty()
                    && !prefix.is_empty()
                    && !contextual
                    && strength < 0.75
                    && text.chars().count() <= 2
                    && !prefix.ends_with(&text)
                {
                    continue;
                }
                if !matches.contains(&text) {
                    matches.push(text);
                }
            }
        }
        if let Some(old) = self.legacy.get(raw)
            && !matches.contains(old)
        {
            matches.push(old.clone());
        }
        matches.truncate(4);
        matches
    }

    fn remove(&mut self, k: Key) {
        self.rows.remove(&k);
        self.dirty.insert(k);
    }

    fn drop_fragments(&mut self, raw: &str, value: &Value) {
        if let Value::Blob(b) = value
            && linked(value).is_none()
        {
            for (i, byte) in b.iter().step_by(9).enumerate() {
                if byte & 128 != 0 {
                    self.remove(fragment(raw, b, i));
                }
            }
        }
    }

    fn prune_links(&mut self) {
        let mut links: HashSet<_> = self
            .rows
            .values()
            .flatten()
            .filter_map(|e| linked(&e.value).map(<[u8]>::to_vec))
            .collect();
        links.remove(LOCAL.as_slice());
        if links.is_empty() {
            return;
        }
        for (&k, entries) in &self.rows {
            for e in entries {
                links.remove(&owner(k, &e.value));
                if links.is_empty() {
                    return;
                }
            }
        }
        self.unlink(&links);
    }

    fn unlink(&mut self, links: &HashSet<Vec<u8>>) {
        self.rows.retain(|k, rows| {
            let n = rows.len();
            rows.retain(|e| linked(&e.value).is_none_or(|id| !links.contains(id)));
            if n != rows.len() {
                self.dirty.insert(*k);
            }
            !rows.is_empty()
        });
    }

    fn bump(&mut self, k: Key, value: Value, mut amount: f64, deliberate: bool, raw: &str) {
        let today = day();
        let bucket = self.rows.entry(k).or_default();
        let current = bucket
            .iter()
            .find(|e| e.value == value)
            .map_or(0., |e| e.score(today));
        if deliberate {
            let previous = self.challenge.take();
            let best = bucket.iter().map(|e| e.score(today)).fold(0., f64::max);
            if best > current {
                let id = owner(k, &value);
                if previous.is_some_and(|(v, ts)| v == id && ts.elapsed() < Duration::from_secs(90))
                {
                    amount = amount.max(0.8 * best + 0.2 - current);
                } else {
                    self.challenge = Some((id, Instant::now()));
                }
            }
        }
        let inferred = linked(&value).is_some();
        let mut dropped = None;
        if bucket.len() >= 4 && current == 0. {
            let (idx, victim) = bucket
                .iter()
                .enumerate()
                .min_by(|(_, a), (_, b)| a.score(today).total_cmp(&b.score(today)))
                .unwrap();
            if inferred && linked(&victim.value).is_none() {
                return;
            }
            dropped = Some(bucket.remove(idx).value);
        }
        bucket.retain(|e| e.value != value);
        if !inferred && amount >= 0.5 {
            for e in &mut *bucket {
                e.weight *= 0.8;
            }
        }
        let entry = Entry {
            value,
            weight: (current + amount).min(if inferred { 0.85 } else { MAX_WEIGHT }),
            day: today,
        };
        if let Some(text) = entry.word() {
            self.lengths.insert(text.chars().count());
        }
        bucket.push(entry);
        self.dirty.insert(k);
        if let Some(old) = dropped {
            self.drop_fragments(raw, &old);
        }
    }

    pub fn record(
        &mut self,
        parts: &[Part],
        explicit: bool,
        prefix: &str,
        hint: &str,
        previous: &str,
    ) -> bool {
        if parts.is_empty() || parts.len() > PHRASE {
            return false;
        }
        let raw: String = parts.iter().map(|p| p.keys.as_str()).collect();
        let text: String = parts.iter().map(|p| p.text.as_str()).collect();
        let n = text.chars().count();
        let mut prefix = tail(prefix, 2);
        if !han(&text) || sensitive(&format!("{prefix}{text}")) {
            return false;
        }
        let mut code = canonical(&raw, hint);
        if n > PHRASE {
            if !explicit
                || parts.len() != 1
                || hint.is_empty()
                || pinyin::offsets(
                    &raw,
                    parts[0].mode,
                    &hint.split_whitespace().collect::<Vec<_>>(),
                )
                .is_none()
            {
                return false;
            }
            let Some((k, token)) = correction(&code, previous, &text) else {
                return false;
            };
            self.reload();
            self.break_context();
            self.bump(
                k,
                Value::Blob([LOCAL.as_slice(), token.as_bytes()].concat()),
                0.65,
                false,
                "",
            );
            return self.save(None);
        }
        if !valid(&raw, &text)
            || !parts
                .iter()
                .all(|p| valid(p.keys.trim_end_matches('\''), &p.text))
        {
            return false;
        }
        self.reload();
        if !explicit {
            self.challenge = None;
            for context in [prefix, ""] {
                for r in [&code, &raw] {
                    let k = key(r, context);
                    if let Some(found) = self.rows.get(&k).and_then(|v| {
                        v.iter()
                            .find(|e| self.resolve(r, context, e).as_ref() == Some(&text))
                    }) {
                        if found.weight == MAX_WEIGHT && found.day == day() && self.dirty.is_empty()
                        {
                            return true;
                        }
                        self.bump(k, found.value.clone(), 0.2, false, r);
                        return self.save(None);
                    }
                }
            }
            return false;
        }
        let joined = parts.len() > 1 || n > WORD;
        if joined || (!hint.is_empty() && n >= 4) {
            prefix = "";
        }
        let mut start = 0;
        let sounds: Vec<_> = code.split('\'').collect();
        let mapped: Option<Vec<_>> = parts
            .iter()
            .map(|p| {
                let stop = start + p.text.chars().count();
                let span = sounds.get(start..stop)?;
                start = stop;
                let aligned = match p.mode {
                    Mode::Full => span.concat() == p.keys.replace('\'', ""),
                    Mode::Double => p.keys.len() == span.len() * 2,
                };
                aligned.then(|| span.join("'") + if stop < n { "'" } else { "" })
            })
            .collect();
        let keys = mapped
            .filter(|_| start == sounds.len())
            .unwrap_or_else(|| parts.iter().map(|p| p.keys.clone()).collect());
        code = keys.concat();
        let mut recipe = vec![];
        let mut units = Vec::new();
        for (part, keys) in parts.iter().zip(&keys) {
            let chars: Vec<_> = part.text.chars().collect();
            let size = chars.len();
            for (i, chunk) in chars.chunks(WORD).enumerate() {
                let word: String = chunk.iter().collect();
                let slice = &keys[i * WORD * keys.len() / size
                    ..((i + 1) * WORD * keys.len() / size).min(keys.len())];
                if slice.is_empty() || slice.len() > 127 {
                    return false;
                }
                recipe.push(slice.len() as u8 | if size > WORD { 128 } else { 0 });
                let k = slice.trim_end_matches('\'');
                recipe.extend(&key(k, &word)[..8]);
                units.push((k, word, size > WORD));
            }
        }
        let mut seen = String::new();
        for (idx, (k, word, frag)) in units.into_iter().enumerate() {
            let id = if frag {
                fragment(&code, &recipe, idx)
            } else {
                key(
                    k,
                    if seen.is_empty() {
                        prefix
                    } else {
                        tail(&seen, 2)
                    },
                )
            };
            seen.push_str(&word);
            let value = Value::Text(word);
            if !self.dirty.contains(&id)
                || self
                    .rows
                    .get(&id)
                    .is_none_or(|v| !v.iter().any(|e| e.value == value))
            {
                self.bump(id, value, 1., !joined, &code);
            }
        }
        let source = key(&code, "");
        let value = if n > WORD {
            Value::Blob(recipe)
        } else {
            Value::Text(text.clone())
        };
        if joined {
            self.bump(source, value.clone(), 1., true, &code);
        } else if !prefix.is_empty() {
            self.bump(source, value.clone(), 0.55, false, &code);
        }
        if !hint.is_empty()
            && n >= 4
            && let Some(rows) = self.rows.get(&source)
        {
            let today = day();
            let winner = rows
                .iter()
                .max_by(|a, b| a.score(today).total_cmp(&b.score(today)));
            if winner.is_some_and(|e| e.value == value) {
                if rows.len() > 1 {
                    self.unlink(
                        &rows
                            .iter()
                            .filter(|e| e.value != value)
                            .map(|e| owner(source, &e.value))
                            .collect(),
                    );
                }
                if let Some((k, word)) = correction(&code, previous, &text) {
                    let mut blob = owner(source, &value);
                    blob.extend(word.as_bytes());
                    self.bump(k, Value::Blob(blob), 0.65, false, &code);
                }
            }
        }
        self.save(None)
    }

    pub fn forget(&mut self, raw: &str, text: &str, prefix: &str, hint: &str) -> bool {
        self.reload();
        self.challenge = None;
        for context in [tail(prefix, 2), ""] {
            for code in [&canonical(raw, hint), raw] {
                let k = key(code, context);
                let Some(entries) = self.rows.get(&k) else {
                    continue;
                };
                let dropped: Vec<_> = entries
                    .iter()
                    .filter(|e| self.resolve(code, context, e).as_deref() == Some(text))
                    .map(|e| e.value.clone())
                    .collect();
                if dropped.is_empty() {
                    continue;
                }
                self.rows
                    .get_mut(&k)
                    .unwrap()
                    .retain(|e| !dropped.contains(&e.value));
                for value in dropped {
                    self.drop_fragments(code, &value);
                }
                self.dirty.insert(k);
            }
        }
        if self.dirty.is_empty() && text.chars().count() > PHRASE {
            let sounds: Vec<_> = hint.split_whitespace().collect();
            let chars: Vec<_> = text.chars().collect();
            if sounds.len() == chars.len() {
                let mut found = None;
                for start in 2..chars.len() {
                    let context: String = chars[start - 2..start].iter().collect();
                    for end in start + 2..=(start + 4).min(chars.len()) {
                        let k = key(&sounds[start..end].join("'"), &context);
                        if let Some(rows) = self.rows.get(&k)
                            && let Some(idx) = rows.iter().position(|e| {
                                linked(&e.value) == Some(&LOCAL)
                                    && e.word().is_some_and(|s| {
                                        s.chars().eq(chars[start..end].iter().copied())
                                    })
                            })
                            && found.replace((k, idx)).is_some()
                        {
                            return false;
                        }
                    }
                }
                if let Some((k, i)) = found {
                    self.rows.get_mut(&k).unwrap().remove(i);
                    self.dirty.insert(k);
                }
            }
        }
        self.save(Some((raw, text)))
    }

    pub fn adapt(&self, raw: &str, reading: &Reading, prefix: &str) -> Option<(String, String)> {
        if self.lengths.is_empty() {
            return None;
        }
        let base = &reading.choices.first()?.text;
        let chars: Vec<_> = base.chars().collect();
        let sounds: Vec<_> = reading.hint.split_whitespace().collect();
        let n = chars.len();
        if n < 3 || n != sounds.len() || !han(base) {
            return None;
        }
        let points = pinyin::offsets(raw, reading.mode, &sounds)?;
        let mut best = vec![0.; n + 1];
        let mut back = vec![None; n + 1];
        let mut manual = String::new();
        let mut manual_score = 0.;
        for stop in 1..=n {
            best[stop] = best[stop - 1];
            for len in (2..=WORD.min(stop))
                .rev()
                .filter(|l| self.lengths.contains(l))
            {
                let start = stop - len;
                if start == 0 && stop == n {
                    continue;
                }
                let code = raw[points[start]..points[stop]].trim_end_matches('\'');
                let before = format!(
                    "{}{}",
                    if start >= 2 { "" } else { prefix },
                    chars[start.saturating_sub(2)..start]
                        .iter()
                        .collect::<String>()
                );
                let Some((word, weight, contextual)) = self
                    .hits(code, &before, &sounds[start..stop].join("'"))
                    .into_iter()
                    .next()
                else {
                    continue;
                };
                if word.chars().count() != len
                    || weight < 0.5
                    || !contextual && (len == 2 || len == 3 && weight < 1.8)
                {
                    continue;
                }
                let old = chars[start..stop].iter().collect::<String>();
                if super::protected(&old) != super::protected(&word) {
                    if (3..=4).contains(&len)
                        && weight >= 1.8
                        && weight > manual_score
                        && super::protected(&old).is_empty()
                        && let Some(digit) = word
                            .chars()
                            .skip(1)
                            .take(len - 2)
                            .find(|&c| "零〇一二三四五六七八九十".contains(c))
                    {
                        let left = chars[..start].iter().collect::<String>();
                        let right = chars[stop..].iter().collect::<String>();
                        let new = format!("{left}{word}{right}");
                        if super::protected(base)
                            == [super::protected(&left), super::protected(&right)].concat()
                            && super::protected(&new)
                                == [
                                    super::protected(&left),
                                    vec![digit.to_string().as_str()],
                                    super::protected(&right),
                                ]
                                .concat()
                        {
                            manual = new;
                            manual_score = weight;
                        }
                    }
                    continue;
                }
                let score = best[start]
                    + weight.min(3.)
                    + len as f64 * 0.35
                    + if contextual { 1.5 } else { 0. };
                if score > best[stop] {
                    best[stop] = score;
                    back[stop] = Some((start, word));
                }
            }
        }
        if best[n] == 0. && manual.is_empty() {
            return None;
        }
        let mut end = n;
        let mut chunks = vec![];
        while end > 0 {
            if let Some((start, word)) = back[end].take() {
                end = start;
                chunks.push(word);
            } else {
                end -= 1;
                chunks.push(chars[end].to_string());
            }
        }
        let mut revised = chunks.into_iter().rev().collect::<String>();
        if &revised == base || super::protected(&revised) != super::protected(base) {
            revised.clear();
        }
        Some((revised, manual))
    }
}
