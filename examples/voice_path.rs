use serde::Deserialize;
use std::io::{self, BufRead, Write};
use std::time::Instant;

const MAX: usize = 112;
const FEATURES: usize = 110;
const WIDTH: usize = 32;
const HEAD: usize = WIDTH / 2;

#[derive(Deserialize)]
struct Arc(String, u32, u32, Vec<f32>);

impl Arc {
    fn relation(&self, other: &Self) -> usize {
        let distance = |gap| [3, 8, 19].partition_point(|&n| n < gap);
        let bucket = if self.1 > other.2 {
            3 + distance(self.1 - other.2)
        } else if other.1 > self.2 {
            7 + distance(other.1 - self.2)
        } else if self.1 == other.1 {
            1
        } else {
            2
        };
        bucket + 11 * usize::from(self.0 == other.0)
    }
}

#[derive(Deserialize)]
struct Linear {
    weight: Vec<Vec<f32>>,
    bias: Vec<f32>,
}

fn dot(x: &[f32], y: &[f32]) -> f32 {
    x.iter().zip(y).map(|(a, b)| a * b).sum()
}

impl Linear {
    fn fits(&self, n: usize, m: usize) -> bool {
        self.bias.len() == m && self.weight.len() == m && self.weight.iter().all(|w| w.len() == n)
    }

    fn apply<const M: usize>(&self, x: &[f32]) -> [f32; M] {
        std::array::from_fn(|i| dot(&self.weight[i], x) + self.bias[i])
    }
}

#[derive(Deserialize)]
struct Norm {
    weight: [f32; WIDTH],
    bias: [f32; WIDTH],
}

type Row = [f32; WIDTH];

impl Norm {
    fn residual(&self, x: Row, y: Row) -> Row {
        let z: Row = std::array::from_fn(|i| x[i] + y[i]);
        let mean = z.iter().sum::<f32>() / WIDTH as f32;
        let v = z.map(|a| a - mean);
        let scale = (dot(&v, &v) / WIDTH as f32 + 1e-5).sqrt().recip();
        std::array::from_fn(|i| v[i] * scale * self.weight[i] + self.bias[i])
    }
}

#[derive(Deserialize)]
struct Model {
    mean: Vec<f32>,
    std: Vec<f32>,
    input: Linear,
    qkv: Linear,
    time: [[f32; 22]; 2],
    out: Linear,
    norm: Norm,
    up: Linear,
    down: Linear,
    last: Norm,
    readout: Linear,
}

fn sigmoid(x: f32) -> f32 {
    (1. + (-x).exp()).recip()
}

fn silu(x: f32) -> f32 {
    x * sigmoid(x)
}

impl Model {
    fn valid(&self) -> bool {
        self.mean.len() == FEATURES
            && self.std.len() == FEATURES
            && self.std.iter().all(|&x| x > 0.)
            && self.input.fits(FEATURES, WIDTH)
            && self.qkv.fits(WIDTH, WIDTH * 3)
            && self.out.fits(WIDTH, WIDTH)
            && self.up.fits(WIDTH, WIDTH * 2)
            && self.down.fits(WIDTH * 2, WIDTH)
            && self.readout.fits(WIDTH, 1)
    }

    fn scores(&self, arcs: &[Arc]) -> Vec<f32> {
        let x: Vec<Row> = arcs
            .iter()
            .map(|arc| {
                let z: [f32; FEATURES] = std::array::from_fn(|i| {
                    ((arc.3[i] - self.mean[i]) / self.std[i]).clamp(-5., 5.)
                });
                self.input.apply::<WIDTH>(&z).map(silu)
            })
            .collect();
        let qkv: Vec<[f32; WIDTH * 3]> = x.iter().map(|z| self.qkv.apply(z)).collect();
        (0..arcs.len())
            .map(|i| {
                let mut context = [0.; WIDTH];
                let mut logits = [0.; MAX];
                let logits = &mut logits[..arcs.len()];
                for (head, bias) in self.time.iter().enumerate() {
                    let start = head * HEAD;
                    let query = &qkv[i][start..start + HEAD];
                    for (j, score) in logits.iter_mut().enumerate() {
                        let k = WIDTH + start;
                        let relation = if i == j {
                            0
                        } else {
                            arcs[i].relation(&arcs[j])
                        };
                        *score = dot(query, &qkv[j][k..k + HEAD]) * 0.25 + bias[relation];
                    }
                    let max = logits.iter().copied().fold(f32::NEG_INFINITY, f32::max);
                    let mut sum = 0.;
                    for (score, v) in logits.iter().zip(&qkv) {
                        let p = (score - max).exp();
                        sum += p;
                        for k in start..start + HEAD {
                            context[k] += p * v[WIDTH * 2 + k];
                        }
                    }
                    for v in &mut context[start..start + HEAD] {
                        *v /= sum;
                    }
                }
                let h = self.norm.residual(x[i], self.out.apply(&context));
                let ff = self.up.apply::<{ WIDTH * 2 }>(&h).map(silu);
                let z = self.last.residual(h, self.down.apply(&ff));
                sigmoid(self.readout.apply::<1>(&z)[0])
            })
            .collect()
    }
}

// Both frame bounds belong to the word. A blank path wins ties.
fn path(arcs: &[Arc], scores: &[f32], cost: f32) -> Vec<usize> {
    let mut best = vec![0.; arcs.len() + 1];
    let mut take = vec![None; arcs.len()];
    for (i, arc) in arcs.iter().enumerate() {
        let prev = arcs[..i].partition_point(|a| a.2 < arc.1);
        let value = best[prev] + (scores[i] - cost);
        best[i + 1] = best[i];
        if value > best[i] {
            best[i + 1] = value;
            take[i] = Some(prev);
        }
    }
    let mut end = arcs.len();
    let mut result = Vec::new();
    while end > 0 {
        end -= 1;
        if let Some(prev) = take[end] {
            result.push(end);
            end = prev;
        }
    }
    result.reverse();
    result
}

fn valid(arcs: &[Arc]) -> bool {
    arcs.len() <= MAX
        && arcs.is_sorted_by_key(|a| a.2)
        && arcs.iter().all(|a| {
            a.1 <= a.2
                && !a.0.is_empty()
                && a.0.bytes().all(|b| b.is_ascii_lowercase())
                && a.3.len() == FEATURES
        })
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let name = args
        .next()
        .ok_or("用法  voice_path model.json cost < arcs.jsonl")?;
    let cost: f32 = args.next().ok_or("缺少选词门槛")?.parse()?;
    let model: Model = serde_json::from_slice(&std::fs::read(name)?)?;
    if !model.valid() || !(0.0..=1.0).contains(&cost) || args.next().is_some() {
        return Err("模型或门槛有误".into());
    }
    let mut output = io::BufWriter::new(io::stdout().lock());
    for line in io::stdin().lock().lines() {
        let arcs: Vec<Arc> = serde_json::from_str(&line?)?;
        if !valid(&arcs) {
            return Err("候选的区间、顺序或特征有误".into());
        }
        let start = Instant::now();
        let scores = model.scores(&arcs);
        if !scores.iter().all(|x| x.is_finite()) {
            return Err("无效分数".into());
        }
        let picks = path(&arcs, &scores, cost);
        let micros = start.elapsed().as_micros();
        serde_json::to_writer(&mut output, &(picks, scores, micros))?;
        writeln!(output)?;
    }
    Ok(output.flush()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn arc(w: &str, a: u32, b: u32) -> Arc {
        Arc(w.into(), a, b, vec![0.; FEATURES])
    }

    #[test]
    fn prefer_two_disjoint_words_to_one_long_word() {
        let a = [arc("a", 0, 1), arc("ab", 0, 3), arc("b", 2, 3)];
        assert_eq!(path(&a, &[0.7, 0.9, 0.7], 0.2), [0, 2]);
        assert_eq!(path(&a, &[0.7, 0.9, 0.7], 0.6), [1]);
        assert!(path(&a, &[0.7, 0.9, 0.7], 0.9).is_empty());
    }
    #[test]
    fn shared_frame_is_a_conflict_but_repetitions_are_legal() {
        let a = [arc("go", 0, 2), arc("goal", 2, 3), arc("go", 3, 3)];
        assert_eq!(path(&a, &[0.7, 0.8, 0.65], 0.2), [0, 2]);
        assert_eq!(a[0].relation(&a[1]), 2);
        assert_eq!(a[0].relation(&a[2]), 18);
        assert_eq!(a[2].relation(&a[0]), 14);
    }
    #[test]
    fn reject_invalid_ranges_and_model_input() {
        assert!(valid(&[]));
        assert!(!valid(&[arc("a", 2, 1)]));
        assert!(!valid(&[arc("a", 2, 3), arc("b", 0, 1)]));
        assert!(!valid(&[Arc("abc".into(), 0, 1, vec![])]));
    }
}
