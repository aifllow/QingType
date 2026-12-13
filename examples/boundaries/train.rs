use super::{content, net::*, parse};
use std::{
    fs,
    io::{self, Write},
};
struct Example {
    ids: Vec<usize>,
    gold: Vec<usize>,
    teacher: Vec<usize>,
}
fn data(path: &str, teacher: &str) -> io::Result<Vec<Example>> {
    let s = fs::read_to_string(path)?;
    if !teacher.is_empty() && s.lines().count() != teacher.lines().count() {
        return Err(io::Error::other("标注与语料行数不符"));
    }
    Ok(s.lines()
        .zip(teacher.lines().chain(std::iter::repeat("")))
        .filter_map(|(l, t)| {
            let (ids, gold) = parse(l);
            let teacher = if content(l).eq(content(t)) {
                parse(t).1
            } else {
                vec![]
            };
            (3..=80)
                .contains(&gold.len())
                .then_some(Example { ids, gold, teacher })
        })
        .collect())
}
const WEIGHTS: Probs = [0.28, 1., 1., 1.3];
fn train(m: &Model, g: &mut Model, row: &Example, alpha: f32) {
    let n = row.gold.len();
    let mut states = vec![Token::default(); n];
    m.forward(&row.ids, &mut states);
    let mut grad = vec![[0.; D]; n];
    let b = &m.block;
    let gs = &mut g.block;
    for (i, t) in states.iter().enumerate() {
        let label = row.gold[i];
        let mut p = t.prob;
        let a = if row.teacher.len() == n { alpha } else { 0. };
        p[label] -= 1. - a;
        if a > 0. {
            p[row.teacher[i]] -= a
        }
        for z in &mut p {
            *z *= WEIGHTS[label]
        }
        let mut d = [0.; H];
        for (k, w) in p.into_iter().enumerate() {
            add(&mut gs.out[k], &t.activation, w);
            gs.prior[k] += w;
            add(&mut d, &b.out[k], w);
        }
        let mut dh = [0.; D];
        for (k, w) in d.into_iter().enumerate() {
            if t.activation[k] > 0. {
                gs.bias[k] += w;
                add(&mut gs.hidden[k], &t.norm, w);
                add(&mut dh, &b.hidden[k], w)
            }
        }
        let sub = dot(&dh, &t.norm) / D as f32;
        for (k, v) in dh.iter_mut().enumerate() {
            *v = (*v - t.norm[k] * sub) * t.scale
        }
        add(&mut grad[i], &dh, 1.);
        let mut dm = [0.; D];
        for (k, v) in dh.into_iter().enumerate() {
            add(&mut gs.value[k], &t.mean, v);
            add(&mut dm, &b.value[k], v)
        }
        let q = apply(&b.query, &t.input);
        let mut dq = [0.; D];
        let center = dot(&t.mean, &dm);
        for j in range(i, n) {
            let k = j + R - i;
            let p = t.attention[k];
            let x = &states[j].input;
            let logit = p * (dot(x, &dm) - center);
            gs.pos[k] += logit;
            add(&mut grad[j], &dm, p);
            add(&mut grad[j], &q, logit * FACTOR);
            add(&mut dq, x, logit * FACTOR);
        }
        for (k, v) in dq.into_iter().enumerate() {
            add(&mut gs.query[k], &t.input, v);
            add(&mut grad[i], &b.query[k], v)
        }
    }
    for (i, r) in grad.iter().enumerate() {
        for (k, v) in r.as_chunks::<E>().0.iter().enumerate() {
            add(&mut g.table[row.ids[i + k]], v, 1.)
        }
    }
}
fn eval(m: &Model, rows: &[Example]) {
    let (mut hits, mut all, mut truth, mut posn) = ([0usize; C], [0usize; C], [0usize; C], 0);
    for r in rows {
        let mut s = vec![Token::default(); r.gold.len()];
        m.forward(&r.ids, &mut s);
        for (t, &y) in s.iter().zip(&r.gold) {
            let pred = (0..4)
                .max_by(|&i, &j| t.prob[i].total_cmp(&t.prob[j]))
                .unwrap();
            truth[y] += 1;
            all[pred] += 1;
            hits[y] += usize::from(pred == y);
            if y == 0 && pred == 2 {
                posn += 1
            }
        }
    }
    let f: [String; C] = std::array::from_fn(|i| match all[i] + truth[i] {
        0 => "—".into(),
        total => format!("{:.3}", 2. * hits[i] as f32 / total as f32),
    });
    println!("F1 [{}]  false breaks {posn}/{}", f.join(", "), truth[0]);
}
fn update(v: &mut f32, grad: &mut f32, acc: &mut f32, step: f32) {
    let x = (*grad).clamp(-8., 8.);
    *grad = 0.;
    *acc += x * x;
    *v -= step * x / (*acc + 0.001).sqrt()
}
pub fn fit(train_path: &str, dev: &str, labels: &str, prefix: &str) -> io::Result<()> {
    let teacher = fs::read_to_string(labels)?;
    let mut rows = data(train_path, &teacher)?;
    let test = data(dev, "")?;
    if rows.is_empty() || test.is_empty() {
        return Err(io::Error::other("请检查训练集和验证集"));
    }
    println!(
        "{} train {} dev {} teacher",
        rows.len(),
        test.len(),
        rows.iter().filter(|r| !r.teacher.is_empty()).count()
    );
    let mut seed = 617385u64;
    let mut rng = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let mut g = Model::empty();
    let mut acc = g.clone();
    let mut net = g.clone();
    for v in net.params() {
        *v = (rng() as i64 as f32 / i64::MAX as f32) * 0.16
    }
    net.block.pos = std::array::from_fn(|i| -0.13 * (i.abs_diff(R) as f32));
    let mut used = vec![false; VOCAB];
    let mut selected = vec![];
    for ep in 0..10 {
        let start = std::time::Instant::now();
        for i in 1..rows.len() {
            rows.swap(i, rng() as usize % (i + 1))
        }
        let step = 0.047 * (1. - ep as f32 * 0.063);
        for batch in rows.chunks(24) {
            for row in batch {
                train(&net, &mut g, row, 0.25);
                for &k in &row.ids {
                    if !used[k] {
                        selected.push(k);
                        used[k] = true
                    }
                }
            }
            for k in selected.drain(..) {
                used[k] = false;
                for j in 0..E {
                    update(
                        &mut net.table[k][j],
                        &mut g.table[k][j],
                        &mut acc.table[k][j],
                        step,
                    )
                }
            }
            for ((v, d), a) in net
                .block
                .params()
                .zip(g.block.params())
                .zip(acc.block.params())
            {
                update(v, d, a, step * 0.7)
            }
        }
        print!("{} {:.1}s ", ep + 1, start.elapsed().as_secs_f32());
        eval(&net, &test);
        let mut out = io::BufWriter::new(fs::File::create(format!("{}-{}.bin", prefix, ep + 1))?);
        for v in net.params() {
            out.write_all(&v.to_le_bytes())?
        }
        out.flush()?;
    }
    Ok(())
}

#[test]
fn gradient_matches_finite_differences() {
    let (ids, gold) = parse("花开了，要出门吗？");
    let row = Example {
        ids,
        gold,
        teacher: parse("花开了。要出门吗？").1,
    };
    let mut m = Model::empty();
    for (i, v) in m.params().enumerate() {
        *v = (i as f32 * 1.354).sin() * 0.13
    }
    m.block.bias.fill(1.);
    let mut g = Model::empty();
    train(&m, &mut g, &row, 0.25);
    let loss = |m: &Model| {
        let mut states = vec![Token::default(); row.gold.len()];
        m.forward(&row.ids, &mut states);
        states
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let y = row.gold[i];
                -WEIGHTS[y] as f64
                    * (0.75 * (t.prob[y] as f64).ln() + 0.25 * (t.prob[row.teacher[i]] as f64).ln())
            })
            .sum::<f64>()
    };
    let eps = 0.001;
    for (i, w) in g
        .params()
        .enumerate()
        .filter(|(i, w)| i % 127 == 0 && w.abs() > 1e-5 || *i == id('花') * E)
    {
        let value = m.params().nth(i).unwrap();
        let origin = *value;
        *value = origin + eps;
        let upper = loss(&m);
        *m.params().nth(i).unwrap() = origin - eps;
        let lower = loss(&m);
        *m.params().nth(i).unwrap() = origin;
        let approx = (upper - lower) / (2. * eps as f64);
        assert!((approx - *w as f64).abs() < 0.003, "{i} {w} {approx}");
    }
}

#[test]
fn mismatched_text_cannot_supply_labels() {
    let tmp = tempfile::NamedTempFile::new().unwrap();
    fs::write(tmp.path(), "到A区。\n等五分钟？\n").unwrap();
    assert!(data(tmp.path().to_str().unwrap(), "到A区。").is_err());
    let rows = data(tmp.path().to_str().unwrap(), "到B区。\n等五分钟。").unwrap();
    assert!(rows[0].teacher.is_empty());
    assert_eq!(rows[1].teacher.last(), Some(&2));
}
