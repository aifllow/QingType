use super::prepare::pinyin;
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{self, Write},
    path::Path,
};

const BEAM: usize = 64;
const MAX_EDGE: usize = 4 * 6;
const HOMOPHONES: usize = 32;
pub(super) type Words<'a> = HashMap<String, Vec<(&'a str, f64)>>;

fn graph<'a>(chars: &'a str, phrases: &'a str) -> Words<'a> {
    lexicon(chars, phrases, false)
}

pub(super) fn lexicon<'a>(chars: &'a str, phrases: &'a str, separated: bool) -> Words<'a> {
    let mut single = HashMap::<String, HashSet<char>>::new();
    let mut dict = Words::new();
    for (data, one) in [(chars, true), (phrases, false)] {
        for row in data.lines() {
            let mut f = row.split('\t');
            let (Some(word), Some(sound), Some(n)) = (
                f.next(),
                f.next(),
                f.next().and_then(|v| v.parse::<u32>().ok()),
            ) else {
                continue;
            };
            let len = word.chars().count();
            if !(1..=4).contains(&len)
                || one != (len == 1)
                || !word.chars().all(|c| ('㐀'..='鿿').contains(&c))
            {
                continue;
            }
            let code = pinyin(&sound.to_lowercase());
            let parts = code.split_whitespace();
            if parts.clone().count() != len || parts.clone().any(|p| p.len() > 6) {
                continue;
            }
            if one {
                single
                    .entry(code.trim().into())
                    .or_default()
                    .insert(word.chars().next().unwrap());
            } else if !parts
                .clone()
                .zip(word.chars())
                .all(|(k, c)| single.get(k).is_some_and(|v| v.contains(&c)))
            {
                continue;
            }
            dict.entry(if separated {
                code.trim().to_owned()
            } else {
                parts.collect()
            })
            .or_default()
            .push((word, f64::from(n.max(1))));
        }
    }
    let mut total = 0.;
    for edges in dict.values_mut() {
        edges.sort_unstable_by(|a, b| a.0.cmp(b.0).then(b.1.total_cmp(&a.1)));
        edges.dedup_by_key(|e| e.0);
        total += edges.iter().map(|e| e.1).sum::<f64>();
    }
    for edges in dict.values_mut() {
        edges.sort_unstable_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(b.0)));
        edges.truncate(HOMOPHONES);
        for (_, n) in edges {
            *n = (*n / total).ln();
        }
    }
    dict
}

// Each byte boundary keeps the best path for each distinct spelling.
fn decode(dict: &Words, raw: &str) -> Vec<(String, f64)> {
    let mut paths = vec![vec![(String::new(), 0.)]];
    for end in 1..=raw.len() {
        let mut best: Vec<(String, f64)> = Vec::new();
        for i in end.saturating_sub(MAX_EDGE)..end {
            let Some(edges) = dict.get(&raw[i..end]) else {
                continue;
            };
            for (prefix, base) in &paths[i] {
                for &(word, cost) in edges {
                    let score = base + cost;
                    if best.len() == BEAM && score < best[BEAM - 1].1 {
                        break;
                    }
                    let text = prefix.clone() + word;
                    let pos = best.partition_point(|(w, p)| *p > score || *p == score && w < &text);
                    if pos >= BEAM {
                        break;
                    }
                    if let Some(old) = best.iter().position(|(w, _)| w == &text) {
                        if best[old].1 >= score {
                            continue;
                        }
                        best.remove(old);
                    }
                    best.insert(pos, (text, score));
                    best.truncate(BEAM);
                }
            }
        }
        paths.push(best);
    }
    paths.pop().unwrap()
}

pub fn run(dir: &Path) -> io::Result<()> {
    let chars = fs::read_to_string(dir.join("zi.dict.yaml"))?;
    let phrases = fs::read_to_string(dir.join("jichu.dict.yaml"))?;
    let dict = graph(&chars, &phrases);
    let mut out = io::BufWriter::new(io::stdout().lock());
    for line in io::stdin().lines() {
        let raw = line?;
        if !(1..=96).contains(&raw.len()) || !raw.bytes().all(|b| b.is_ascii_lowercase()) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "每行只能有一串小写全拼",
            ));
        }
        write!(out, "{raw}")?;
        for (word, _) in decode(&dict, &raw) {
            write!(out, "\t{word}")?
        }
        writeln!(out)?;
    }
    out.flush()
}

#[test]
fn split_without_hints_and_merge_duplicate_paths() {
    let dict = graph(
        "西\txī\t10\n安\tān\t12\n先\txiān\t8",
        "西安\txī ān\t20\n先安\txī ān\t500",
    );
    let paths = decode(&dict, "xian");
    assert_eq!(
        paths.iter().map(|p| p.0.as_str()).collect::<Vec<_>>(),
        ["西安", "先"]
    );
    assert!(decode(&dict, "zz").is_empty());
}

#[test]
fn repeat_rows_cannot_change_segmentation() {
    let chars = "西\txi\t10\n安\tan\t11\n先\txian\t4";
    let row = "西安\txi an\t2\n";
    let one = decode(&graph(chars, row), "xian");
    assert_eq!(one[0].0, "西安");
    assert_eq!(one, decode(&graph(chars, &row.repeat(2)), "xian"));
}

#[test]
fn ties_follow_spelling_at_both_limits() {
    let rows: Vec<_> = ('一'..='鿿')
        .take(33)
        .map(|c| format!("{c}\ta\t1\n"))
        .collect();
    let keys = rows.concat();
    let rev = rows.into_iter().rev().collect::<String>();
    let dict = graph(&keys, "");
    assert_eq!(dict["a"].len(), 32);
    let got = decode(&dict, "aa");
    assert_eq!(got.len(), 64);
    assert!(got.windows(2).all(|pair| pair[0].0 < pair[1].0));
    assert_eq!(got, decode(&graph(&rev, ""), "aa"));
}

#[test]
fn four_long_syllables_and_no_unverified_readings() {
    let dict = graph(
        "双\tshuang\t1",
        "双双双双\tshuang shuang shuang shuang\t10\n双双\tshuang shang\t12",
    );
    assert!(dict.contains_key(&"shuang".repeat(4)));
    assert!(!dict.contains_key("shuangshang"));
}
