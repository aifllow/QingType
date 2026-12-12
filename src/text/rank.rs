use super::{lexicon::Lexicon, terms};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};

pub type Dictionary = BTreeMap<String, Vec<(String, u8)>>;
pub type Features = [f32; 18];

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Model {
    pub weights: Features,
    pub threshold: f32,
    pub margin: f32,
}

#[derive(Clone)]
pub struct Proposal {
    pub name: String,
    pub features: Features,
}

#[derive(Clone)]
pub struct Decision {
    pub range: std::ops::Range<usize>,
    pub options: Vec<Proposal>,
}

impl Model {
    pub fn valid(&self) -> bool {
        self.weights.iter().all(|w| w.abs() <= 100.)
            && (0.0..=100.).contains(&self.threshold)
            && (0.0..=100.).contains(&self.margin)
    }

    pub fn score(&self, x: &Features) -> f32 {
        self.weights.iter().zip(x).map(|(w, x)| w * x).sum()
    }

    pub fn choose<'a>(&self, choices: &'a [Proposal]) -> Option<&'a str> {
        let mut winner = None;
        let (mut best, mut next) = (0., 0.);
        for item in choices {
            let score = self.score(&item.features);
            if score > best {
                next = best;
                best = score;
                winner = Some(item.name.as_str());
            } else if score > next {
                next = score;
            }
        }
        winner.filter(|_| best > self.threshold && best - next > self.margin)
    }

    pub fn rewrite(&self, text: &mut String, decisions: &[Decision]) {
        for d in decisions.iter().rev() {
            if let Some(name) = self.choose(&d.options) {
                text.replace_range(d.range.clone(), name);
            }
        }
    }
}

pub fn key(word: &str) -> String {
    String::from_utf8(terms::sound(&word.to_ascii_lowercase())).unwrap()
}

#[derive(Default)]
pub(super) struct Index {
    words: HashMap<String, (String, u8)>,
    phonetic: HashMap<String, Vec<String>>,
}

impl Index {
    pub fn build(data: Dictionary) -> Option<Self> {
        let mut index = Self::default();
        for (code, list) in data {
            if list.is_empty() || list.len() > 2048 {
                return None;
            }
            let mut bucket = Vec::with_capacity(list.len());
            for (word, weight) in list {
                if !(1..=32).contains(&word.len())
                    || !word.bytes().all(|c| c.is_ascii_alphabetic())
                    || key(&word) != code
                    || weight == 0
                {
                    return None;
                }
                let lower = word.to_ascii_lowercase();
                if index.words.insert(lower.clone(), (word, weight)).is_some() {
                    return None;
                }
                bucket.push(lower);
            }
            index.phonetic.insert(code, bucket);
        }
        Some(index)
    }

    pub fn word(&self, lower: &str) -> Option<(&str, u8)> {
        self.words.get(lower).map(|(w, n)| (w.as_str(), *n))
    }

    fn neighbors<'a>(&'a self, raw: &str, witnesses: &[&str; 3]) -> BTreeSet<&'a str> {
        let mut names = BTreeSet::new();
        let mut add = |s: &str| {
            if s != raw
                && s.len() >= 3
                && let Some((key, _)) = self.words.get_key_value(s)
            {
                names.insert(key.as_str());
            }
        };
        for i in 0..raw.len() {
            let end = (i + 6).min(raw.len());
            for j in i + 1..=end {
                if j == i + 1 || j == raw.len() || raw[j..].starts_with(&raw[i..j]) {
                    add(&format!("{}{}", &raw[..i], &raw[j..]));
                }
            }
        }
        let mut tmp = String::with_capacity(raw.len() + 1);
        for i in 0..=raw.len() {
            for ch in 'a'..='z' {
                tmp.clear();
                tmp.push_str(&raw[..i]);
                tmp.push(ch);
                tmp.push_str(&raw[i..]);
                add(&tmp);
                if i < raw.len() {
                    tmp.remove(i + 1);
                    add(&tmp);
                }
            }
        }
        if let Some(bucket) = self.phonetic.get(&key(raw))
            && bucket.len() <= 48
        {
            for s in bucket {
                if s.len().abs_diff(raw.len()) <= 2
                    && (s.starts_with(&raw[..2]) || s.ends_with(&raw[raw.len() - 2..]))
                {
                    add(s);
                }
            }
        }
        for w in witnesses {
            if w.len() >= 4
                && w.len().abs_diff(raw.len()) <= 5
                && (w.starts_with(&raw[..3]) || w.ends_with(&raw[raw.len() - 4..]))
            {
                add(w);
            }
        }
        names
    }
}

fn echo(raw: &str, name: &str) -> bool {
    if raw.len() <= name.len() {
        return false;
    }
    let n = raw.len() - name.len();
    (n..=name.len()).any(|i| {
        raw[..i] == name[..i] && raw[i..i + n] == name[i - n..i] && raw[i + n..] == name[i..]
    })
}

pub fn english(s: &str) -> Vec<String> {
    terms::english()
        .find_iter(s)
        .map(|m| m.as_str().to_ascii_lowercase())
        .collect()
}

impl Lexicon {
    pub fn decisions(&self, text: &str, readings: [&str; 3], protected: &[&str]) -> Vec<Decision> {
        if self.index.words.is_empty() || !text.bytes().any(|b| b.is_ascii_alphabetic()) {
            return vec![];
        }
        let heard = english(text);
        let other = readings.map(english);
        let mut decisions = Vec::new();
        for (pos, m) in terms::english().find_iter(text).enumerate() {
            let raw = &heard[pos];
            if m.as_str().bytes().skip(1).any(|c| c.is_ascii_uppercase())
                && m.as_str().bytes().any(|c| c.is_ascii_lowercase())
                || !(4..=30).contains(&raw.len())
                || !raw.bytes().all(|b| b.is_ascii_alphabetic())
                || self.canonical(raw).is_some()
                || terms::custom(raw, protected)
                || terms::literal(text, m)
                || self.index.word(raw).is_some()
                || terms::established(raw)
            {
                continue;
            }
            let witnesses = other.each_ref().map(|line| {
                if line.len() == heard.len() {
                    return line[pos].as_str();
                }
                line.iter()
                    .find(|s| {
                        s.len() >= 4
                            && !heard.contains(s)
                            && (s.starts_with(&raw[..3]) || s.ends_with(&raw[raw.len() - 3..]))
                    })
                    .map_or("", String::as_str)
            });
            if witnesses
                .iter()
                .any(|w| !w.is_empty() && terms::custom(w, protected))
            {
                continue;
            }
            let candidates = self.index.neighbors(raw, &witnesses);
            let mut options = Vec::new();
            let prefix = super::tail(&text[..m.start()], 16);
            let suffix = super::head(&text[m.end()..], 16);
            for &name in &candidates {
                if terms::custom(name, protected)
                    || self.canonical(name).is_some_and(|canonical| {
                        !witnesses.contains(&name)
                            && self.infer(raw, prefix, suffix) != Some(canonical)
                    })
                {
                    continue;
                }
                let (standard, weight) = self.index.word(name).unwrap();
                let common = raw
                    .bytes()
                    .zip(name.bytes())
                    .take_while(|(x, y)| x == y)
                    .count();
                let norm = raw.len().max(name.len()) as f32;
                let features = [
                    1.,
                    echo(raw, name) as u8 as f32,
                    (key(raw) == key(name)) as u8 as f32,
                    terms::one_edit(raw, name) as u8 as f32,
                    common as f32 / norm,
                    raw.len().abs_diff(name.len()) as f32 / norm,
                    (raw.starts_with(name)) as u8 as f32,
                    (name.starts_with(raw)) as u8 as f32,
                    (witnesses[0] == name) as u8 as f32,
                    (witnesses[1] == name) as u8 as f32,
                    (witnesses[2] == name) as u8 as f32,
                    (witnesses[0] == raw) as u8 as f32,
                    (witnesses[1] == raw) as u8 as f32,
                    (witnesses[2] == raw) as u8 as f32,
                    f32::from(weight) / 255.,
                    1. / candidates.len() as f32,
                    (terms::established(name)) as u8 as f32,
                    f32::from(self.affinity(standard, prefix, suffix)) / 255.,
                ];
                let replacement = self.canonical(name).unwrap_or(standard);
                options.push(Proposal {
                    name: replacement.to_owned(),
                    features,
                });
            }
            if !options.is_empty() {
                decisions.push(Decision {
                    range: m.range(),
                    options,
                })
            }
        }
        decisions
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::lexicon;

    #[test]
    fn abstains_on_a_tie_or_a_weak_match() {
        let model = Model {
            weights: [1.; 18],
            threshold: 1.,
            margin: 0.5,
        };
        let candidate = |name: &str, score: f32| {
            let mut features = Features::default();
            features[0] = score;
            Proposal {
                name: name.into(),
                features,
            }
        };
        for score in [0., 1., 1.5] {
            assert_eq!(
                model.choose(&[candidate("one", score), candidate("two", 1.)]),
                None
            );
        }
        assert_eq!(
            model.choose(&[candidate("one", 2.), candidate("two", 1.)]),
            Some("one")
        );
    }

    #[test]
    fn protects_literals_and_personal_words() {
        let words = lexicon::current();
        for s in [
            "账号是teachching",
            "/teachching/usr",
            "teachching.rs",
            "@teachching",
            "我的 TeachChing",
            "变量 teachching",
            "“teachching”",
        ] {
            assert!(words.decisions(s, ["teaching"; 3], &[]).is_empty(), "{s}");
        }
        for entry in ["teachching", "teaching"] {
            assert!(
                words
                    .decisions("teachching", ["teaching"; 3], &[entry])
                    .is_empty()
            );
        }
        assert!(
            words
                .decisions("gitthub", [""; 3], &[])
                .iter()
                .flat_map(|d| &d.options)
                .all(|p| p.name != "GitHub")
        );
    }

    #[test]
    fn evidence_and_hotwords_are_bounded() {
        let words = lexicon::current();
        assert!(echo("childrenren", "children"));
        assert!(echo("teachching", "teaching"));
        assert!(!echo("teaching", "teaching"));
        let cases = words.decisions("teachching", ["teaching", "", "teachching"], &[]);
        let choice = cases[0]
            .options
            .iter()
            .find(|c| c.name == "teaching")
            .unwrap();
        assert_eq!(choice.features[8..14], [1., 0., 0., 0., 0., 1.]);
        let mut hints = String::new();
        words.hotwords(&mut hints, "请把代码提交到 GitHub 仓库");
        assert!(hints.split(',').any(|w| w == "GitHub"), "{hints}");
        assert!(hints.split(',').count() <= 8 && hints.len() <= 128);
    }
}
