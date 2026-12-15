use super::{Arc, Encoder, Linear, WIDTH, draft::Reading, finite, silu};
use serde::Deserialize;
use std::collections::HashMap;
use std::fs::File;
use std::io::BufReader;

type Links = HashMap<String, Vec<(String, f32)>>;

const SIGNALS: &[usize] = &[
    1, 2, 3, 7, 8, 9, 10, 11, 15, 16, 20, 21, 30, 31, 32, 41, 42, 51, 52, 53, 106, 108,
];
const WORD: usize = SIGNALS.len() + 6;
const DIM: usize = 14 + 2 * WORD;

#[derive(Deserialize)]
struct Scorer {
    #[serde(flatten)]
    net: Encoder,
    readout: Linear,
    margin: f32,
    schema: u8,
    preserve_count: bool,
}

#[derive(Deserialize)]
pub(super) struct Choice {
    links: Links,
    model: Option<Scorer>,
}

impl Choice {
    pub(super) fn load(file: String, predict: bool) -> Result<Self, Box<dyn std::error::Error>> {
        let input = BufReader::new(File::open(file)?);
        let data: Self = if predict {
            serde_json::from_reader(input)?
        } else {
            Self {
                links: serde_json::from_reader(input)?,
                model: None,
            }
        };
        if predict
            && data.model.as_ref().is_none_or(|m| {
                m.schema != 2
                    || !m.net.valid(DIM)
                    || !m.readout.fits(WIDTH, 1)
                    || !m.margin.is_finite()
                    || m.margin < 0.
            })
        {
            return Err("选路模型无效".into());
        }
        if data.links.values().any(|row| {
            row.len() > 32
                || row
                    .iter()
                    .any(|(w, p)| w.is_empty() || !p.is_finite() || *p < 0.)
        }) {
            return Err("语境关联表无效".into());
        }
        Ok(data)
    }

    pub(super) fn features(
        &self,
        arcs: &[Arc],
        scores: &[f32],
        text: &str,
        draft: &[String],
        paths: &[Reading<'_>],
    ) -> Vec<Vec<f32>> {
        let english: Vec<_> = draft
            .iter()
            .map(String::as_str)
            .filter(|w| w.as_bytes()[0].is_ascii_alphabetic())
            .collect();
        let mut evidence = vec![[0.; WORD]; arcs.len()];
        for i in paths
            .iter()
            .flat_map(|p| p.2.iter().copied())
            .collect::<std::collections::BTreeSet<_>>()
        {
            let Arc(w, _, _, x) = &arcs[i];
            let p = scores[i];
            let row = &mut evidence[i];
            let mut total = 0.;
            let mut peak = 0_f32;
            for (part, weight) in self.links.get(w).into_iter().flatten() {
                if text.contains(part) {
                    total += weight;
                    peak = peak.max(*weight);
                }
            }
            row[..6].copy_from_slice(&[
                p,
                ((p + 1e-5) / (1.00001 - p)).ln(),
                total,
                peak,
                f32::from(english.contains(&w.as_str())),
                f32::from(w.len() < 3),
            ]);
            for (out, &j) in row[6..].iter_mut().zip(SIGNALS) {
                *out = x[j];
            }
        }
        let Reading(best, top, base) = &paths[0];
        let original_len = english.iter().map(|w| w.len()).sum::<usize>();
        paths
            .iter()
            .enumerate()
            .map(|(i, Reading(seq, s, ids))| {
                let n = seq.len();
                let a = base.iter().zip(ids).take_while(|(x, y)| x == y).count();
                let b = base[a..]
                    .iter()
                    .rev()
                    .zip(ids[a..].iter().rev())
                    .take_while(|(x, y)| x == y)
                    .count();
                let overlap = common(seq, &english);
                let letters = seq.iter().map(|w| w.len()).sum::<usize>();
                let add = &seq[a..n - b];
                let drop = &best[a..best.len() - b];
                let mut x = Vec::with_capacity(DIM);
                x.extend([
                    top - s,
                    (i as f32).ln_1p(),
                    f32::from(i == 0),
                    n as f32,
                    add.len() as f32,
                    drop.len() as f32,
                    a as f32,
                    b as f32,
                    (english.len() - overlap) as f32,
                    (n - overlap) as f32,
                    letters as f32,
                    letters as f32 - original_len as f32,
                    seq.windows(2).filter(|w| w[0] == w[1]).count() as f32,
                    f32::from(add.iter().any(|w| drop.contains(w))),
                ]);
                for part in [&ids[a..n - b], &base[a..base.len() - b]] {
                    let mut sum = [0.; WORD];
                    for &word in part {
                        for (z, y) in sum.iter_mut().zip(evidence[word]) {
                            *z += y;
                        }
                    }
                    x.extend(sum);
                }
                x
            })
            .collect()
    }

    pub(super) fn select(&self, rows: &[Vec<f32>]) -> Result<usize, &'static str> {
        let m = self.model.as_ref().ok_or("缺少选路模型")?;
        let x: Vec<_> = rows
            .iter()
            .map(|r| m.net.project::<DIM>(r).map(silu))
            .collect();
        let y = m.net.encode(&x, 0..x.len(), 0..x.len(), |_, _| 1);
        let values: Vec<_> = y.iter().map(|r| m.readout.apply::<1>(r)[0]).collect();
        if !finite(&values) {
            return Err("选路分数无效");
        }
        Ok(pick(&values, m.margin, |i| {
            !m.preserve_count || rows[i][3] >= rows[0][3]
        }))
    }
}

fn pick(values: &[f32], margin: f32, eligible: impl Fn(usize) -> bool) -> usize {
    let mut choice = 0;
    for i in 1..values.len() {
        if eligible(i) && values[i] > values[0] + margin && values[i] > values[choice] {
            choice = i;
        }
    }
    choice
}

fn common(a: &[&str], b: &[&str]) -> usize {
    let mut row = vec![0; a.len() + 1];
    for v in b {
        let mut prev = 0;
        for (i, u) in a.iter().enumerate() {
            let next = if u == v {
                prev + 1
            } else {
                row[i + 1].max(row[i])
            };
            prev = std::mem::replace(&mut row[i + 1], next);
        }
    }
    row[a.len()]
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn repetitions_use_their_own_acoustic_frames() {
        let model = Choice {
            links: HashMap::new(),
            model: None,
        };
        let arcs = [
            super::super::tests::arc("go", 0, 0),
            super::super::tests::arc("go", 4, 4),
        ];
        for (id, scores) in [(0, [0.95, 0.02]), (1, [0.02, 0.95])] {
            let paths = [
                Reading(vec!["go"], 0.9, vec![id]),
                Reading(vec!["go", "go"], 0.8, vec![0, 1]),
            ];
            let x = model.features(&arcs, &scores, "go", &["go".into()], &paths);
            assert_eq!(x[1].len(), DIM);
            assert_eq!(x[1][14], 0.02);
        }
    }

    #[test]
    fn ties_keep_original_and_repetitions_need_evidence() {
        assert_eq!(pick(&[1., 1.1, 1.25], 0.25, |_| true), 0);
        assert_eq!(pick(&[1., 1.3, 1.5, 1.5], 0.25, |_| true), 2);
        assert_eq!(pick(&[1., 1.5, 1.3], 0.25, |i| i != 1), 2);
        assert_eq!(common(&["we", "we", "go"], &["go", "we", "go"]), 2);
    }
}
