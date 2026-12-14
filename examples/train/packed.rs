use super::graph::{HOMOPHONES, Readings};
use std::{
    collections::HashMap,
    fs::File,
    io::{self, BufRead, BufReader},
    path::Path,
};

pub(super) struct Entry {
    key: u64,
    text: [u16; 4],
    pub score: f64,
}

impl Entry {
    pub fn chars(&self) -> impl Iterator<Item = char> + '_ {
        self.text.iter().map(|&v| char::from_u32(v as u32).unwrap())
    }
}

#[derive(Default)]
pub(super) struct Words {
    codes: HashMap<String, u16>,
    entries: Vec<Entry>,
}

impl Words {
    pub fn open(dir: &Path) -> io::Result<Self> {
        let open = |name: &str| File::open(dir.join(name)).map(BufReader::new);
        Self::read([open("zi.dict.yaml")?, open("jichu.dict.yaml")?])
    }

    pub fn read(files: [impl BufRead; 2]) -> io::Result<Self> {
        let mut readings = Readings::default();
        let mut dict = Self::default();
        let mut row = String::new();
        for (index, mut input) in files.into_iter().enumerate() {
            loop {
                row.clear();
                if input.read_line(&mut row)? == 0 {
                    break;
                }
                let Some((word, code, score)) =
                    readings.parse(row.trim_end_matches(['\n', '\r']), index == 0)
                else {
                    continue;
                };
                let mut key = 0;
                let mut text = [0; 4];
                for (pos, (s, c)) in code.split_whitespace().zip(word.chars()).enumerate() {
                    let next = u16::try_from(dict.codes.len() + 1)
                        .map_err(|_| io::ErrorKind::InvalidData)?;
                    let id = *dict.codes.entry(s.to_owned()).or_insert(next);
                    key = key << 16 | u64::from(id);
                    text[pos] = c as u16;
                }
                dict.entries.push(Entry { key, text, score });
            }
        }
        let items = &mut dict.entries;
        items.sort_unstable_by(|a, b| {
            (a.key, a.text)
                .cmp(&(b.key, b.text))
                .then(b.score.total_cmp(&a.score))
        });
        items.dedup_by_key(|v| (v.key, v.text));
        let total = items.iter().map(|w| w.score).sum::<f64>();
        for group in items.chunk_by_mut(|a, b| a.key == b.key) {
            group.sort_by(|a, b| b.score.total_cmp(&a.score));
            for item in group.iter_mut().take(HOMOPHONES) {
                item.score = (item.score / total).ln()
            }
        }
        Ok(dict)
    }

    pub fn get(&self, sounds: &[&str]) -> Option<&[Entry]> {
        let mut key = 0;
        for s in sounds {
            key = key << 16 | u64::from(*self.codes.get(*s)?);
        }
        let start = self.entries.partition_point(|v| v.key < key);
        let words = &self.entries[start..];
        let n = words
            .iter()
            .take(HOMOPHONES)
            .take_while(|e| e.key == key)
            .count();
        (n > 0).then_some(&words[..n])
    }
}
