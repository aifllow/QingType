mod recovery;

use super::{lexicon::Lexicon, table::Table, terms};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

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
    fallback: Option<String>,
    first_in_segment: bool,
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
        let mut recovered = false;
        for d in decisions.iter().rev() {
            let best = self.choose(&d.options).or_else(|| {
                if recovered {
                    return None;
                }
                let word = d.fallback.as_deref()?;
                recovered = true;
                Some(word)
            });
            if let Some(name) = best {
                text.replace_range(d.range.clone(), name);
            }
            if d.first_in_segment {
                recovered = false;
            }
        }
    }
}

pub fn key(word: &str) -> String {
    String::from_utf8(terms::sound(&word.to_ascii_lowercase())).unwrap()
}

#[derive(Default)]
pub(super) struct Index {
    words: Table,
    phonetic: Table,
}

impl<'de> Deserialize<'de> for Index {
    fn deserialize<D: serde::Deserializer<'de>>(decoder: D) -> Result<Self, D::Error> {
        use serde::de::{Error, MapAccess, Visitor};
        struct Buckets;
        impl<'de> Visitor<'de> for Buckets {
            type Value = Index;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("发音索引")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Index, A::Error> {
                let mut index = Index::default();
                let mut codes = std::collections::HashSet::new();
                while let Some((code, list)) = map.next_entry::<String, Vec<(String, u8)>>()? {
                    if list.is_empty() || list.len() > 2048 {
                        return Err(Error::custom("同音候选数量不正确"));
                    }
                    for (word, weight) in list {
                        if !(1..=32).contains(&word.len())
                            || !word.bytes().all(|c| c.is_ascii_alphabetic())
                            || key(&word) != code
                            || weight == 0
                        {
                            return Err(Error::custom("词条与音码不符"));
                        }
                        let lower = word.to_ascii_lowercase();
                        index.words.push(&lower, &word, weight);
                        index.phonetic.push(&code, &lower, 0);
                    }
                    if !codes.insert(code) {
                        return Err(Error::custom("重复音码"));
                    }
                }
                index.words.index();
                index.phonetic.index();
                if !index.words.unique() {
                    return Err(Error::custom("重复拼写"));
                }
                Ok(index)
            }
        }
        decoder.deserialize_map(Buckets)
    }
}

#[test]
fn duplicate_codes_are_invalid() {
    let data = r#"{"cd":[["cat",15]],"cd":[["cut",16]]}"#;
    assert!(serde_json::from_str::<Index>(data).is_err());
    assert!(serde_json::from_str::<Index>(r#"{"cd":[["cat",15],["cut",16]]}"#).is_ok());
}

impl Index {
    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }
    pub fn word(&self, lower: &str) -> Option<(&str, u8)> {
        self.words.get(lower)
    }

    fn neighbors<'a>(&'a self, raw: &str, witnesses: &[&str; 3]) -> BTreeSet<&'a str> {
        let mut names = BTreeSet::new();
        let mut add = |s: &str| {
            if s != raw
                && s.len() >= 3
                && let Some(key) = self.words.stored_key(s)
            {
                names.insert(key);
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
        letter_edits(raw, &mut add);
        let code = key(raw);
        let bucket = self.phonetic.values(&code);
        if bucket.clone().nth(48).is_none() {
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

fn letter_edits(raw: &str, mut add: impl FnMut(&str)) {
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
        self.timed_decisions(text, readings, protected, |_| None)
    }

    pub(crate) fn timed_decisions<'a>(
        &self,
        text: &str,
        readings: [&str; 3],
        protected: &[&str],
        align: impl Fn(&str) -> Option<[&'a str; 2]>,
    ) -> Vec<Decision> {
        if self.index.words.is_empty() || !text.bytes().any(|b| b.is_ascii_alphabetic()) {
            return vec![];
        }
        let heard = english(text);
        let other = readings.map(english);
        let mut decisions = Vec::new();
        let mixed = std::cell::LazyCell::new(|| {
            other.iter().any(|s| !s.is_empty())
                && !super::sensitive(text)
                && text.chars().any(|c| matches!(c, '㐀'..='鿿'))
                && heard
                    .iter()
                    .filter(|w| {
                        w.len() >= 4
                            && !terms::established(w)
                            && self.canonical(w).is_none()
                            && self.index.word(w).is_none()
                    })
                    .nth(1)
                    .is_none()
        });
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
            let prefix = super::tail(&text[..m.start()], 16);
            let suffix = super::head(&text[m.end()..], 16);
            let proposal = |name: &str, count: usize, witnesses: [&str; 3]| {
                let (standard, weight) = self.index.word(name).unwrap_or((name, 0));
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
                    1. / count as f32,
                    (terms::established(name)) as u8 as f32,
                    f32::from(self.affinity(standard, prefix, suffix)) / 255.,
                ];
                let replacement = self.canonical(name).unwrap_or(standard);
                Proposal {
                    name: replacement.to_owned(),
                    features,
                }
            };
            let mut options = Vec::new();
            for &name in &candidates {
                if terms::custom(name, protected)
                    || self.canonical(name).is_some_and(|canonical| {
                        !witnesses.contains(&name)
                            && self.infer(raw, prefix, suffix) != Some(canonical)
                    })
                {
                    continue;
                }
                options.push(proposal(name, candidates.len(), witnesses));
            }
            let fallback = if heard.iter().filter(|w| *w == raw).nth(1).is_some() {
                None
            } else {
                let repeated = witnesses[0] == raw
                    && terms::english()
                        .find_iter(readings[0])
                        .nth(pos)
                        .is_some_and(|w| w.as_str() == raw && !terms::literal(readings[0], w));
                let donor = |name: &str| {
                    repeated
                        && terms::english()
                            .find_iter(text)
                            .zip(terms::english().find_iter(readings[0]))
                            .any(|(a, b)| {
                                a.as_str() == name
                                    && b.as_str() == name
                                    && !terms::literal(text, a)
                                    && !terms::literal(readings[0], b)
                            })
                        && !recovery::competing_edit(self, raw)
                };
                recovery::choose(m.as_str(), &options, *mixed, donor)
                    .map(|i| &options[i].name)
                    .filter(|name| self.canonical(name).is_none())
                    .cloned()
                    .or_else(|| {
                        if !repeated {
                            return None;
                        }
                        let word = recovery::interior(self, m.as_str(), protected)?;
                        recovery::restore(m.as_str(), proposal(word, 1, witnesses))
                    })
                    .or_else(|| {
                        let [a, b] = align(m.as_str())?;
                        recovery::aligned(m.as_str(), [a, b], protected, &heard, |s, n| {
                            proposal(s, n, [a, witnesses[1], b])
                        })
                    })
            };
            if !options.is_empty() || fallback.is_some() {
                decisions.push(Decision {
                    range: m.range(),
                    options,
                    fallback,
                    first_in_segment: decisions.is_empty(),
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
    fn recovery_follows_the_active_threshold_once_per_segment() {
        let decision = |i, first_in_segment, score| {
            let mut features = [0.; 18];
            features[0] = score;
            Decision {
                range: i..i + 1,
                options: vec![
                    Proposal {
                        name: "first".into(),
                        features,
                    },
                    Proposal {
                        name: "second".into(),
                        features: [0.; 18],
                    },
                ],
                fallback: Some("second".into()),
                first_in_segment,
            }
        };
        let choices = [
            decision(0, true, 0.),
            decision(2, false, 2.),
            decision(4, true, 0.),
        ];
        for (threshold, expected) in [(1., "second first second"), (3., "a second second")] {
            let mut text = "a b c".to_string();
            Model {
                weights: [1.; 18],
                threshold,
                margin: 0.5,
            }
            .rewrite(&mut text, &choices);
            assert_eq!(text, expected);
        }
    }

    #[test]
    fn time_aligned_rivals_respect_the_original_and_literal_text() {
        let dict = lexicon::current();
        let run = |text: &str, reserved: &[&str], timed: bool| {
            let votes = dict.timed_decisions(text, ["discus", "", "discuss"], reserved, |_| {
                timed.then_some(["discus", "discuss"])
            });
            let mut out = text.to_string();
            dict.model.as_ref().unwrap().rewrite(&mut out, &votes);
            out
        };
        if terms::ENGLISH.words.contains("discus") && terms::ENGLISH.words.contains("discuss") {
            assert_eq!(run("dicus", &[], true), "discuss");
        }
        assert_eq!(run("dicus", &[], false), "dicus");
        for protected in ["dicus", "discus", "discuss"] {
            assert_eq!(run("dicus", &[protected], true), "dicus");
        }
        for text in [
            "discus",
            "DICUS",
            "diCus",
            "dicus.py",
            "“dicus”",
            "dicus dicus",
        ] {
            assert_eq!(run(text, &[], true), text);
        }
    }

    #[test]
    fn one_uncertain_word_can_lose_an_echo_or_regain_missing_letters() {
        let dict = lexicon::current();
        let run = |text: &str, reserved: &[&str]| {
            let mut out = text.to_owned();
            let votes = dict.decisions(text, [text, "", ""], reserved);
            dict.model.as_ref().unwrap().rewrite(&mut out, &votes);
            out
        };
        if terms::ENGLISH.words.contains("colorful") {
            let input = "还要再看 colorfulful 这个例子。";
            assert_eq!(run(input, &[]), "还要再看 colorful 这个例子。");
            for keep in ["colorfulful", "colorful"] {
                assert_eq!(run(input, &[keep]), input);
            }
        }
        if terms::ENGLISH.words.contains("customer") {
            assert_eq!(run("再看 cusomer 的例子", &[]), "再看 customer 的例子");
        }
        for literal in [
            "colorfulful",
            "这个叫 colorfulful",
            "变量名是 cusomer",
            "函数名为 colorfulful",
            "参数名：cusomer",
            "文件夹名是 colorfulful",
            "昵称是 cusomer",
            "请保留 cusomer 的拼法",
            "不要把 cusomer 改成别的",
            "就写 colorfulful 这几个字",
            "在终端输入 cusomer",
            "访问 cusomer?a=b",
            "再看 colorfulful:443",
            "访问 cusomer#doc",
            "再看 colorfulful.py",
            "这个 ColorfulFul 例子",
            "保留 happinessapp 这个词",
            "路径 /cusomer/test",
            "再看 colorfulful 和 qzqzqz 两处",
        ] {
            assert_eq!(run(literal, &[]), literal);
        }
    }

    #[test]
    fn repeated_clips_need_a_unique_completion_or_a_local_witness() {
        let lexicon = lexicon::current();
        let run = |s: &str, other: &str, reserved: &[&str]| {
            let mut out = s.to_owned();
            let decisions = lexicon.decisions(s, [other, "", ""], reserved);
            lexicon
                .model
                .as_ref()
                .unwrap()
                .rewrite(&mut out, &decisions);
            out
        };
        for word in [
            "instigations",
            "inrdependent",
            "acvities",
            "conferees",
            "earworms",
            "the call was inlined and we are inclined to keep it",
            "she repots the flowers and reports the results",
        ] {
            assert_eq!(run(word, word, &[]), word);
        }
        let raw = "abities";
        for (text, other) in [
            (raw, ""),
            (raw, "Abities"),
            ("Abities", raw),
            ("账号是abities", raw),
            ("abities abities", "abities abities"),
        ] {
            assert_eq!(run(text, other, &[]), text);
        }
        for custom in [raw, "abilities"] {
            assert_eq!(run(raw, raw, &[custom]), raw);
        }
        if terms::ENGLISH.words.contains("abilities") {
            assert_eq!(run(raw, raw, &[]), "abilities");
        } else {
            assert_eq!(run(raw, raw, &[]), raw);
        }
        if terms::ENGLISH.words.contains("children") {
            let text = "chilren 和 children";
            assert_eq!(run(text, text, &[]), "children 和 children");
            assert_eq!(run("chilren", "chilren", &[]), "chilren");
        }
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
