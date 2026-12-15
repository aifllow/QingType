use super::{Frame, masses, validate};
use std::collections::BTreeMap;
use std::io::{self, BufRead, Write};

type Hit = (String, u32, u32, f64);

fn combine(auto: &Frame, english: &Frame) -> Frame {
    let mut dual = BTreeMap::<u32, f64>::new();
    for (stream, weight) in [(auto, 0.37), (english, 0.63)] {
        let z: f64 = stream.iter().map(|p| p.1.exp()).sum();
        for &(token, score) in stream {
            *dual.entry(token).or_default() += weight * score.exp() / z;
        }
    }
    let peak = dual.values().copied().fold(0., f64::max);
    dual.into_iter()
        .filter_map(|(token, p)| {
            let score = (p / peak).ln() / 1.26;
            (score > -7.4).then_some((token, score))
        })
        .collect()
}

#[derive(Default)]
struct Vote {
    total: f64,
    peak: f64,
    span: (u32, u32),
    support: u8,
}

fn search(
    labels: &[String],
    center: u32,
    start: u32,
    auto: &[Frame],
    english: &[Frame],
) -> Vec<Hit> {
    let mix: Vec<_> = auto
        .iter()
        .zip(english)
        .map(|(x, y)| combine(x, y))
        .collect();
    let mut votes = BTreeMap::<String, Vote>::new();
    for (stream, weight, bit) in [(auto, 0.24, 1), (english, 0.36, 2), (&mix, 0.40, 0)] {
        for (word, l, r, mass) in masses(labels, stream, 80) {
            let (l, r) = (l + start, r + start);
            let gap = l.saturating_sub(center).max(center.saturating_sub(r));
            if gap > 3 || !(2..=24).contains(&word.len()) {
                continue;
            }
            let score = weight * mass * (-0.52 * gap as f64).exp();
            let vote = votes.entry(word).or_default();
            vote.total += score;
            vote.support |= bit;
            if score > vote.peak {
                vote.peak = score;
                vote.span = (l, r);
            }
        }
    }
    let mut hits: Vec<_> = votes
        .into_iter()
        .map(|(word, v)| {
            let score = v.total * if v.support == 3 { 1. } else { 0.7 };
            (word, v.span.0, v.span.1, (score * 1e7).round() / 1e7)
        })
        .collect();
    hits.sort_by(|a, b| b.3.total_cmp(&a.3));
    hits.truncate(12);
    hits
}

fn decode(line: &str, labels: &[String]) -> Result<(String, Vec<Hit>), String> {
    let (key, start, center, a, b): (String, u32, u32, Vec<Frame>, Vec<Frame>) =
        serde_json::from_str(line).map_err(|e| e.to_string())?;
    let last = start.checked_add(a.len().saturating_sub(1) as u32);
    if key.trim().is_empty()
        || a.len() != b.len()
        || !(1..=25).contains(&a.len())
        || last.is_none_or(|end| {
            center.abs_diff(start) > 12
                || center.abs_diff(end) > 12
                || !(start..=end).contains(&center)
        })
        || a.iter().chain(&b).any(|f| f.len() > 32)
    {
        return Err("局部窗口或帧数无效".into());
    }
    validate(&a, labels.len())?;
    validate(&b, labels.len())?;
    Ok((key, search(labels, center, start, &a, &b)))
}

pub(super) fn run(labels: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let mut out = io::BufWriter::new(io::stdout().lock());
    for (i, line) in io::stdin().lock().lines().enumerate() {
        let result = decode(&line?, labels).map_err(|e| format!("输入第 {} 行，{e}", i + 1))?;
        serde_json::to_writer(&mut out, &result)?;
        writeln!(out)?;
    }
    out.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restores_alternatives_and_absolute_frames() {
        let labels = vec!["".into(), " go".into(), " no".into(), "w".into()];
        let line = r#"["a",40,41,[[[1,0],[2,-1]],[[3,0]]],[[[2,0]],[[3,0]]]]"#;
        let (_, hits) = decode(line, &labels).unwrap();
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].0, "now");
        assert_eq!(hits[1].0, "gow");
        assert!(hits.iter().all(|h| (h.1, h.2) == (40, 41)));
    }
    #[test]
    fn rejects_misaligned_or_malformed_frames() {
        for line in [
            r#"["x",5,5,[],[]]"#,
            r#"["x",5,5,[[[0,0]]],[]]"#,
            r#"["x",5,4,[[[0,0]]],[[[0,0]]]]"#,
            r#"["x",0,0,[[[0,0]]],[[[1,0]]]]"#,
            r#"["x",4294967295,4294967295,[[[0,0]],[[0,0]]],[[[0,0]],[[0,0]]]]"#,
        ] {
            assert!(decode(line, &[String::new()]).is_err());
        }
    }
}
