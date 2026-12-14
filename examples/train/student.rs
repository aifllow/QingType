#[path = "../../src/keyboard/attention.rs"]
mod attention;
pub use attention::*;
use std::collections::HashMap;

impl Block {
    pub fn score(&self, x: &[Row], state: &mut State) -> f32 {
        self.cross(x, x, state)
    }
}

#[derive(Default)]
pub struct Stats {
    pub counts: HashMap<u32, [u32; 2]>,
}

pub fn pair(left: char, right: char) -> u32 {
    ((left as u32) << 16) | right as u32
}

impl Stats {
    pub fn counts(&self, a: char, b: char) -> [u32; 2] {
        self.counts.get(&pair(a, b)).copied().unwrap_or_default()
    }

    pub fn features(&self, word: &str, syllables: &[&str], minus: u32) -> Option<Vec<Row>> {
        let n = syllables.len();
        if !(4..=MAX).contains(&n)
            || word.len() != 3 * n
            || !word.chars().all(|c| ('一'..='鿿').contains(&c))
        {
            return None;
        }
        let mut text = ['\0'; MAX + 2];
        for (p, c) in text[1..].iter_mut().zip(word.chars()) {
            *p = c;
        }
        let log = |v: u32| (1.0 + v as f32).ln();
        let seen = |v: u32| log(v.saturating_sub(minus));
        let mut rows = Vec::with_capacity(n);
        for (i, s) in syllables.iter().enumerate() {
            let [a, b, c] = [text[i], text[i + 1], text[i + 2]];
            let [f, x] = self.counts(b, '^');
            let [u, y] = self.counts(a, b);
            let [v, z] = self.counts(b, c);
            let (x, y, z) = (seen(x), seen(y), seen(z));
            let initial = matches!(s.as_bytes().first(), Some(b'a' | b'e' | b'o'));
            rows.push([
                1.,
                i as f32 / (n - 1) as f32,
                (i == 0) as u8 as f32,
                (i + 1 == n) as u8 as f32,
                log(f) * 0.08,
                x * 0.15,
                log(u) * 0.1,
                log(v) * 0.1,
                y * 0.2,
                z * 0.2,
                (y - x) * 0.2,
                (z - x) * 0.2,
                s.len() as f32 * 0.25,
                initial as u8 as f32,
                ("的了着在是吗吧呢啊过到得地和我你他不没".contains(b)) as u8 as f32,
                n as f32 / 12.,
            ]);
        }
        Some(rows)
    }
}
impl Stats {
    pub fn read(bytes: &[u8]) -> Option<Self> {
        if bytes.is_empty() || !bytes.len().is_multiple_of(12) || bytes.len() > 8 * 1024 * 1024 {
            return None;
        }
        let mut counts = HashMap::with_capacity(bytes.len() / 12);
        for triple in bytes.as_chunks::<12>().0 {
            let [k, f, n] = triple.as_chunks::<4>().0 else {
                unreachable!()
            };
            let [k, f, n] = [*k, *f, *n].map(u32::from_le_bytes);
            if counts.insert(k, [f, n]).is_some() {
                return None;
            }
        }
        Some(Self { counts })
    }
}

pub struct Student {
    pub stats: Stats,
    pub block: Block,
}

impl Student {
    pub fn open(weights: &std::path::Path) -> std::io::Result<Self> {
        use std::{fs, io};
        let file = weights.with_file_name("counts.bin");
        if fs::metadata(&file)?.len() > 8 << 20 || fs::metadata(weights)?.len() > 64 << 10 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let stats = Stats::read(&fs::read(file)?).ok_or(io::ErrorKind::InvalidData)?;
        Ok(Self {
            stats,
            block: serde_json::from_slice(&fs::read(weights)?)?,
        })
    }
    pub fn rank(&self, sounds: &[&str], words: &[&str]) -> Option<(usize, f32)> {
        if !(2..=8).contains(&words.len()) {
            return None;
        }
        let mut max = f32::NEG_INFINITY;
        let mut second = f32::NEG_INFINITY;
        let mut winner = 0;
        for (i, word) in words.iter().enumerate() {
            let x = self.stats.features(word, sounds, 0)?;
            let score = self.block.score(&x, &mut State::default()) - 1.6 * (i as f32 + 1.).ln();
            if !score.is_finite() {
                return None;
            }
            if score > max {
                second = max;
                max = score;
                winner = i;
            } else {
                second = second.max(score);
            }
        }
        Some((winner, max - second))
    }
}
