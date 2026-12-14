use serde::Deserialize;
use std::io::{self, BufRead, Write};
use std::time::Instant;

const MAX: usize = 112 + 80;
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

fn anchor(w: &str) -> bool {
    matches!(w.chars().next(), Some('一'..='鿿' | '0'..='9')) && w.chars().count() == 1
}

fn valid(arcs: &[Arc]) -> bool {
    let mut previous = None;
    let mut count = 0;
    arcs.len() <= MAX
        && arcs.is_sorted_by_key(|a| a.2)
        && arcs.iter().all(|Arc(w, l, r, x)| {
            if l > r || x.len() != FEATURES || !x.iter().all(|v| v.is_finite()) {
                return false;
            }
            if anchor(w) {
                count += 1;
                l == r && x[0] == -1. && previous.replace(l) != Some(l)
            } else {
                !w.is_empty() && w.bytes().all(|b| b.is_ascii_lowercase()) && x[0] >= 0.
            }
        })
        && count <= 80
        && arcs.len() - count <= 112
}

fn protected_path(arcs: &[Arc], scores: &[f32], cost: f32) -> Vec<usize> {
    let fixed: Vec<_> = arcs.iter().filter(|a| anchor(&a.0)).map(|a| a.1).collect();
    let weights: Vec<_> = arcs
        .iter()
        .zip(scores)
        .map(|(a, &p)| {
            if anchor(&a.0) {
                1. + cost
            } else {
                let start = fixed.partition_point(|&t| t < a.1.saturating_sub(1));
                if fixed
                    .get(start)
                    .is_some_and(|&t| t <= a.2.saturating_add(1))
                {
                    0.
                } else {
                    p
                }
            }
        })
        .collect();
    path(arcs, &weights, cost)
}

fn resolve_boundary(arcs: &[Arc], scores: &[f32], cost: f32, picks: &mut [usize]) {
    const GUARDED: &str = "0123456789不未无勿没别禁止否一七万三两九二五亖京亿什仟仨伍佰俩倆億兆兩八六十千卄卅卌叁参參叄四壱壹幺廾廿弌弍弎弐拐拾捌柒洞漆玖百皕秭肆萬貮貳贰鈎钩阡陆陌陸零";
    let mut swap = None;
    for (i, Arc(word, l, r, x)) in arcs.iter().enumerate() {
        // Require the English greedy path, dictionary and majority frame mass to agree.
        if scores[i] <= cost
            || scores[i] < 0.8
            || x[0] <= 0.
            || x[2] != 1.
            || x[41] != 1.
            || x[53] <= 0.5
            || word.len() < 2
            || qingyan::text::protected_english(word, &[])
        {
            continue;
        }
        let mut nearby = picks.iter().copied().enumerate().filter(|&(_, j)| {
            let Arc(w, a, b, _) = &arcs[j];
            let margin = u32::from(anchor(w));
            *a <= r.saturating_add(margin) && *b >= l.saturating_sub(margin)
        });
        let Some((pos, j)) = nearby.next() else {
            continue;
        };
        let Arc(w, t, _, _) = &arcs[j];
        if nearby.next().is_some()
            || !anchor(w)
            || t < l
            || t > r
            || GUARDED.contains(w)
            || scores[i] - scores[j] < 0.3
        {
            continue;
        }
        if swap.replace((pos, i)).is_some() {
            return;
        }
    }
    if let Some((pos, i)) = swap {
        picks[pos] = i;
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let name = args
        .next()
        .ok_or("用法  voice_path model.json cost < arcs.jsonl")?;
    let cost: f32 = args.next().ok_or("缺少选词门槛")?.parse()?;
    let model: Model = serde_json::from_slice(&std::fs::read(name)?)?;
    let mode = args.next();
    let joint = mode.is_some();
    let dynamic = match mode.as_deref() {
        None | Some("--joint") => false,
        Some("--dynamic") => true,
        _ => return Err("仅支持 --joint 或 --dynamic".into()),
    };
    if !model.valid() || !(0.0..=1.0).contains(&cost) || args.next().is_some() {
        return Err("模型或门槛有误".into());
    }
    let mut output = io::BufWriter::new(io::stdout().lock());
    for line in io::stdin().lock().lines() {
        let line = line?;
        let (id, arcs): (String, Vec<Arc>) = if joint {
            serde_json::from_str(&line)?
        } else {
            (String::new(), serde_json::from_str(&line)?)
        };
        if !valid(&arcs) || joint && id.trim().is_empty() {
            return Err("候选的区间、顺序或特征有误".into());
        }
        let start = Instant::now();
        let scores = model.scores(&arcs);
        if !scores.iter().all(|x| x.is_finite()) {
            return Err("无效分数".into());
        }
        if joint {
            let mut picks = protected_path(&arcs, &scores, cost);
            if dynamic {
                resolve_boundary(&arcs, &scores, cost, &mut picks);
            }
            let trace: Vec<_> = picks
                .iter()
                .map(|&i| {
                    let Arc(w, l, r, _) = &arcs[i];
                    (w, l, r, scores[i])
                })
                .collect();
            serde_json::to_writer(
                &mut output,
                &(id, trace, start.elapsed().as_micros(), scores),
            )?;
        } else {
            let picks = path(&arcs, &scores, cost);
            serde_json::to_writer(&mut output, &(picks, scores, start.elapsed().as_micros()))?;
        }
        writeln!(output)?;
        if joint {
            output.flush()?;
        }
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
    fn joint_paths_can_switch_languages_without_displacing_han_or_digits() {
        let mut a = [
            arc("发", 0, 0),
            arc("file", 2, 4),
            arc("five", 3, 5),
            arc("7", 6, 6),
            arc("pm", 8, 9),
        ];
        for i in [0, 3] {
            a[i].3[0] = -1.;
        }
        assert!(valid(&a));
        let scores = [0.01, 0.65, 0.99, 0.02, 0.9];
        assert_eq!(path(&a, &scores, 0.2), [2, 4]);
        assert_eq!(protected_path(&a, &scores, 0.2), [0, 1, 3, 4]);
        assert_eq!(protected_path(&a, &scores, 1.), [0, 3]);
        a[0].3[0] = 0.;
        assert!(!valid(&a));
        a[0].3[0] = -1.;
        a[3].0 = "七点".into();
        assert!(!valid(&a));
    }

    fn candidate(word: &str, t: u32) -> Arc {
        let mut a = arc(word, t, t);
        for j in [0, 2, 41, 53] {
            a.3[j] = 1.;
        }
        a
    }

    fn dynamic(arcs: &[Arc], scores: &[f32]) -> Vec<usize> {
        let mut picks = protected_path(arcs, scores, 0.2);
        resolve_boundary(arcs, scores, 0.2, &mut picks);
        picks
    }

    #[test]
    fn require_one_clear_switch_and_protect_meaning() {
        let mut a = [arc("购", 0, 0), candidate("go", 0)];
        assert_eq!(dynamic(&a, &[0.1, 0.95]), [1]);
        assert_eq!(dynamic(&a, &[0.7, 0.95]), [0]);
        assert_eq!(dynamic(&a, &[0.1, 0.79]), [0]);
        for j in [2, 41, 53] {
            a[1].3[j] = 0.5;
            assert_eq!(dynamic(&a, &[0.1, 0.95]), [0]);
            a[1].3[j] = 1.;
        }
        for word in ["不", "三", "7"] {
            a[0] = arc(word, 0, 0);
            assert_eq!(dynamic(&a, &[0.1, 0.95]), [0]);
        }
        for word in ["one", "million", "never", "tomorrow"] {
            a = [arc("购", 0, 0), candidate(word, 0)];
            assert_eq!(dynamic(&a, &[0.1, 0.95]), [0]);
        }
    }

    #[test]
    fn competing_boundaries_and_adjacent_han_keep_the_fixed_path() {
        let mut a = [arc("购", 0, 0), candidate("go", 0), arc("买", 1, 1)];
        assert_eq!(dynamic(&a, &[0.1, 0.95, 0.1]), [0, 2]);
        a[2] = candidate("goal", 0);
        assert_eq!(dynamic(&a, &[0.1, 0.95, 0.94]), [0]);
        a[1] = candidate("go", 1);
        a[2] = arc("买", 2, 2);
        assert_eq!(dynamic(&a, &[0.1, 0.95, 0.1]), [0, 2]);
    }

    #[test]
    fn reject_invalid_ranges_and_model_input() {
        assert!(valid(&[]));
        assert!(!valid(&[arc("a", 2, 1)]));
        assert!(!valid(&[arc("a", 2, 3), arc("b", 0, 1)]));
        assert!(!valid(&[Arc("abc".into(), 0, 1, vec![])]));
    }
}
