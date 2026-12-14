use super::student::*;
use std::io::{self, Write};
use std::{collections::HashMap, fs, path::Path};

fn outer(m: &mut Matrix, a: &Row, b: &Row) {
    for (row, k) in m.iter_mut().zip(a) {
        add(row, b, *k)
    }
}

fn gradient(net: &Block, x: &[Row], context: &[Row], s: &State, loss: f32, g: &mut Block) {
    for (i, token) in x.iter().enumerate() {
        let h = &s.hidden[i];
        let norm = &s.norm[i];
        add(&mut g.read, norm, loss);
        add(&mut g.read, h, loss);
        let mut d = net.read.map(|a| loss * a);
        for (j, value) in h.iter().enumerate() {
            if *value > 0. {
                let v = loss * net.read[j];
                add(&mut g.ff[j], norm, v);
                add(&mut d, &net.ff[j], v);
            }
        }
        add_scaled_norm(&mut d, norm, s.scale[i]);
        let ctx = &s.context[i];
        outer(&mut g.value, &d, ctx);
        let mut dc = [0.; D];
        for (row, v) in net.value.iter().zip(d) {
            add(&mut dc, row, v)
        }
        let avg = dot(&dc, ctx);
        let mut dq = [0.; D];
        for (p, k) in s.attn[i].iter().zip(context) {
            add(&mut dq, k, 0.25 * p * (dot(&dc, k) - avg))
        }
        outer(&mut g.query, &dq, token);
    }
}
fn add_scaled_norm(d: &mut Row, norm: &Row, scale: f32) {
    let coef = dot(d, norm) / D as f32;
    for (v, a) in d.iter_mut().zip(norm) {
        *v = (*v - coef * a) * scale
    }
}
fn params(b: &mut Block) -> impl Iterator<Item = &mut f32> {
    b.query
        .iter_mut()
        .chain(&mut b.value)
        .chain(&mut b.ff)
        .flatten()
        .chain(&mut b.read)
}
fn seed(x: &mut u64) -> u64 {
    *x ^= *x << 13;
    *x ^= *x >> 7;
    *x ^= *x << 17;
    *x
}

pub(super) struct Sample {
    pub answers: Vec<Vec<Row>>,
    pub target: usize,
    pub teacher: Option<usize>,
    pub context: Option<std::sync::Arc<[Row]>>,
}

fn metrics(net: &Block, data: &[Sample], prior: f32) {
    let mut wins = 0;
    let mut lost = 0;
    let mut correct = 0;
    let mut credits = 0;
    for row in data {
        let scores: Vec<_> = row
            .answers
            .iter()
            .enumerate()
            .map(|(j, x)| {
                net.cross(
                    x,
                    row.context.as_deref().unwrap_or(x),
                    &mut State::default(),
                ) - prior * (1. + j as f32).ln()
            })
            .collect();
        let i = (0..scores.len())
            .max_by(|&i, &j| scores[i].total_cmp(&scores[j]))
            .unwrap();
        credits += usize::from(row.target == 0);
        correct += usize::from(i == row.target);
        wins += usize::from(i == row.target && i > 0);
        lost += usize::from(i != row.target && row.target == 0);
    }
    eprintln!(
        "校验 {} 组 首选 {credits} → {correct} 挽回 {wins} 损失 {lost}",
        data.len()
    );
}

pub(super) fn update(stats: &mut Stats, gold: &str, add: bool) {
    let mut prev = '\0';
    let mut bump = |a, b| {
        let count = &mut stats.counts.entry(pair(a, b)).or_default()[1];
        if add {
            *count += 1;
        } else {
            *count -= 1;
        }
    };
    for ch in gold.chars() {
        bump(ch, '^');
        bump(prev, ch);
        prev = ch;
    }
    bump(prev, '\0');
}

pub(super) fn frequencies(dict: &Path) -> io::Result<Stats> {
    let mut stats = Stats::default();
    for file in ["zi", "jichu"] {
        for row in fs::read_to_string(dict.join(format!("{file}.dict.yaml")))?.lines() {
            let mut fields = row.split('\t');
            let Some(word) = fields.next() else { continue };
            if word.len() > 6 {
                continue;
            }
            let Some(freq) = fields.nth(1).and_then(|s| s.parse::<u32>().ok()) else {
                continue;
            };
            let mut letters = word.chars();
            let Some(a) = letters.next() else { continue };
            let b = letters.next().unwrap_or('^');
            if b != '^' && freq < 120 {
                continue;
            }
            let entry = stats.counts.entry(pair(a, b)).or_default();
            entry[0] = entry[0].max(freq);
        }
    }
    Ok(stats)
}

pub fn fit(data: &str, dict: &Path, teachers: &str, folder: &Path) -> io::Result<()> {
    let labels: HashMap<_, _> = teachers
        .lines()
        .filter_map(|l| l.split_once('\t'))
        .collect();
    let mut stats = frequencies(dict)?;
    let rows: Vec<_> = data
        .lines()
        .filter_map(|l| {
            let mut f = l.split('\t');
            Some((f.next()?, f.next()?, f.next()?, f.next()?))
        })
        .collect();
    for &(gold, _, id, _) in &rows {
        if !id.ends_with('0') {
            update(&mut stats, gold, true);
        }
    }
    let (mut train, mut valid) = (vec![], vec![]);
    for (gold, sound, id, options) in rows {
        let words: Vec<_> = options.split('|').collect();
        if !(2..=8).contains(&words.len()) {
            continue;
        }
        let eval = id.ends_with('0');
        let sounds: Vec<_> = sound.split_whitespace().collect();
        let Some(target) = words.iter().position(|w| *w == gold) else {
            continue;
        };
        let Some(answers) = words
            .iter()
            .map(|w| stats.features(w, &sounds, u32::from(!eval)))
            .collect::<Option<Vec<_>>>()
        else {
            continue;
        };
        let teacher = labels
            .get(id)
            .and_then(|s| words.iter().position(|w| w == s));
        let sample = Sample {
            answers,
            target,
            teacher,
            context: None,
        };
        if eval {
            valid.push(sample)
        } else {
            train.push(sample)
        }
    }
    optimize(train, valid, stats, folder, 1.6, "model")
}

pub(super) fn optimize(
    mut train: Vec<Sample>,
    valid: Vec<Sample>,
    stats: Stats,
    folder: &Path,
    prior: f32,
    prefix: &str,
) -> io::Result<()> {
    if train.is_empty() || valid.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "训练集和验证集均需包含有效候选",
        ));
    }
    fs::create_dir_all(folder)?;
    let mut file = io::BufWriter::new(fs::File::create(folder.join("counts.bin"))?);
    let mut support: Vec<_> = stats.counts.into_iter().collect();
    support.sort_unstable();
    for (k, [a, b]) in support {
        file.write_all(&k.to_le_bytes())?;
        file.write_all(&a.to_le_bytes())?;
        file.write_all(&b.to_le_bytes())?;
    }
    file.flush()?;
    eprintln!(
        "训练 {} 组 · 教师标注 {} 组",
        train.len(),
        train.iter().filter(|s| s.teacher.is_some()).count()
    );
    let mut rng = 752_901_331u64;
    let mut net = Block::default();
    for p in params(&mut net) {
        *p = (seed(&mut rng) as i64 as f32) / (i64::MAX as f32) * 0.25;
    }
    let mut m = Block::default();
    let mut v = Block::default();
    let mut states: [State; 8] = std::array::from_fn(|_| State::default());
    for epoch in 0..12 {
        for i in (1..train.len()).rev() {
            train.swap(i, seed(&mut rng) as usize % (i + 1));
        }
        for batch in train.chunks(64) {
            let mut g = Block::default();
            for row in batch {
                let mut scores = [0.; 8];
                let n = row.answers.len();
                for (j, x) in row.answers.iter().enumerate() {
                    scores[j] = net.cross(x, row.context.as_deref().unwrap_or(x), &mut states[j])
                        - prior * (1. + j as f32).ln();
                }
                softmax(&mut scores[..n]);
                let weight = if let Some(t) = row.teacher {
                    scores[t] -= 0.25;
                    scores[row.target] -= 0.75;
                    4.
                } else {
                    scores[row.target] -= 1.;
                    1.
                };
                for (j, x) in row.answers.iter().enumerate() {
                    gradient(
                        &net,
                        x,
                        row.context.as_deref().unwrap_or(x),
                        &states[j],
                        scores[j] * weight,
                        &mut g,
                    );
                }
            }
            for (((p, g), m), v) in params(&mut net)
                .zip(params(&mut g))
                .zip(params(&mut m))
                .zip(params(&mut v))
            {
                let x = *g / 64.;
                *m = 0.9 * *m + 0.1 * x;
                *v = 0.999 * *v + 0.001 * x * x;
                *p -= 0.004 / (1. + epoch as f32 * 0.12) * (*m / ((*v).sqrt() + 1e-7) + 0.001 * *p);
            }
        }
        eprint!("第 {} 轮　", epoch + 1);
        metrics(&net, &valid, prior);
        fs::write(
            folder.join(format!("{prefix}-{epoch}.json")),
            serde_json::to_vec(&net)?,
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gradients_match_central_differences() {
        let mut net = Block::default();
        let mut rng = 121;
        for v in params(&mut net) {
            *v = (seed(&mut rng) as i64 as f32) / (i64::MAX as f32) * 0.2;
        }
        let stats = Stats::default();
        let x = stats
            .features("早上见面", &["zao", "shang", "jian", "mian"], 0)
            .unwrap();
        let mut state = State::default();
        net.score(&x, &mut state);
        let mut grads = Block::default();
        gradient(&net, &x, &x, &state, 1., &mut grads);
        for i in [0, 2 * D + 3, D * D + 5, D * D * 2 + 8, D * D * 3 + 2] {
            let mut sample = |delta: f32| {
                let mut m = net.clone();
                *params(&mut m).nth(i).unwrap() += delta;
                m.score(&x, &mut state)
            };
            let numerical = (sample(0.001) - sample(-0.001)) / 0.002;
            assert!((numerical - *params(&mut grads).nth(i).unwrap()).abs() < 0.002);
        }
    }
}
