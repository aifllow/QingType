//! Score one aligned English word at a time. The caller supplies normalized
//! words, features in training order and a permission bit from the original
//! transcript (including case, verbatim spans and surrounding context).
//! Input JSONL  `[old, [[word, features, allowed], ...]]`
//! Output JSONL `[chosen, best_probability, lead_over_second]`
//! For `--check` append those three expected values to each input row.

use std::collections::HashSet;
use std::io::{self, BufRead, Write};

const USAGE: &str = "word_score MODEL.weights [MIN_PROBABILITY MIN_LEAD] [--check]";
const TOLERANCE: f64 = 1e-10;
type Candidate = (String, Vec<f64>, bool);
type Decision<'a> = (&'a str, f64, f64);

struct Model {
    weights: Vec<f64>,
    cut: f64,
    margin: f64,
}

impl Model {
    fn new(weights: Vec<f64>, cut: f64, margin: f64) -> Result<Self, &'static str> {
        if !matches!(weights.len(), 72 | 80 | 85 | 93) || !weights.iter().all(|w| w.is_finite()) {
            return Err("模型需要 72、80、85 或 93 个有限权重");
        }
        if !(0.0..=1.0).contains(&cut) || !(0.0..=1.0).contains(&margin) {
            return Err("概率和领先门槛必须在 0 到 1 之间");
        }
        Ok(Self {
            weights,
            cut,
            margin,
        })
    }

    fn probability(&self, features: &[f64]) -> Result<f64, &'static str> {
        if features.len() != self.weights.len() {
            return Err("特征维数与模型不一致");
        }
        let z = features
            .iter()
            .zip(&self.weights)
            .map(|(x, w)| x * w)
            .sum::<f64>();
        if !z.is_finite() {
            return Err("特征或加权分数无效");
        }
        Ok(1.0 / (1.0 + (-z.clamp(-40., 40.)).exp()))
    }

    fn choose<'a>(
        &self,
        old: &'a str,
        candidates: &'a [Candidate],
    ) -> Result<Decision<'a>, &'static str> {
        let mut words = HashSet::with_capacity(candidates.len());
        let mut best = old;
        let mut allowed = false;
        let (mut first, mut second) = (-1., -1.);
        // A protected winner vetoes the edit. Filtering it before scoring
        // would also exaggerate the lead of another candidate.
        for (word, features, ok) in candidates {
            if word.is_empty()
                || !word.bytes().all(|c| c.is_ascii_lowercase())
                || !words.insert(word.as_str())
            {
                return Err("候选必须是互不重复的小写英文单词");
            }
            let p = self.probability(features)?;
            if p > first {
                second = first;
                first = p;
                best = word;
                allowed = *ok;
            } else if p > second {
                second = p;
            }
        }
        if words.len() < 2 || !words.contains(old) {
            return Err("每个词位需要原词和至少一个其他候选");
        }
        let lead = first - second;
        let chosen = if allowed && first >= self.cut && lead >= self.margin {
            best
        } else {
            old
        };
        Ok((chosen, first, lead))
    }
}

fn process(
    model: &Model,
    input: impl BufRead,
    mut output: impl Write,
    check: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut count = 0usize;
    let mut max_error = 0f64;
    for line in input.lines() {
        count += 1;
        let line = line?;
        let parse_error = |e| format!("第 {count} 行格式无效，{e}");
        let (old, options, expected) = if check {
            let (old, options, word, p, lead): (String, Vec<Candidate>, String, f64, f64) =
                serde_json::from_str(&line).map_err(parse_error)?;
            (old, options, Some((word, p, lead)))
        } else {
            let (old, options): (String, Vec<Candidate>) =
                serde_json::from_str(&line).map_err(parse_error)?;
            (old, options, None)
        };
        let result = model
            .choose(&old, &options)
            .map_err(|e| format!("第 {count} 行，{e}"))?;
        if let Some((word, p, lead)) = expected {
            let error = (result.1 - p).abs().max((result.2 - lead).abs());
            if result.0 != word || error > TOLERANCE {
                return Err(format!("第 {count} 行结果不一致，最大绝对误差 {error:.3e}").into());
            }
            max_error = max_error.max(error);
        } else {
            serde_json::to_writer(&mut output, &result)?;
            writeln!(output)?;
        }
    }
    if count == 0 {
        return Err("缺少待评分的词位".into());
    }
    if check {
        writeln!(
            output,
            "{count} 个词位全部一致，最大绝对误差 {max_error:.3e}"
        )?;
    }
    output.flush()?;
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.len() == 1 && args[0] == "--help" {
        println!("{USAGE}");
        println!("每行输入 [原词, [[小写英文词, 特征向量, 上游允许替换], ...]]，候选需含原词。");
        println!("输出 [最终词, 最高概率, 领先值]。默认最低概率 0.25，最低领先值 0.06。");
        println!("使用 --check 时，请将三个预期输出字段追加到每行输入中，逐行核验。");
        return Ok(());
    }
    let check = args.last().is_some_and(|s| s == "--check");
    if check {
        args.pop();
    }
    let (path, cut, margin) = match args.as_slice() {
        [path] => (path, 0.25, 0.06),
        [path, cut, margin] => (
            path,
            cut.to_str().ok_or(USAGE)?.parse()?,
            margin.to_str().ok_or(USAGE)?.parse()?,
        ),
        _ => return Err(USAGE.into()),
    };
    let weights = serde_json::from_slice(&std::fs::read(path)?)?;
    let model = Model::new(weights, cut, margin)?;
    process(
        &model,
        io::stdin().lock(),
        io::BufWriter::new(io::stdout().lock()),
        check,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model() -> Model {
        Model::new(vec![1.; 72], 0.25, 0.06).unwrap()
    }

    fn candidate(word: &str, score: f64, allowed: bool) -> Candidate {
        let mut x = vec![0.; 72];
        x[0] = score;
        (word.into(), x, allowed)
    }

    #[test]
    fn uses_all_components_and_clips_like_training() {
        for n in [72, 80, 85, 93] {
            let m = Model::new(vec![0.5; n], 0.25, 0.06).unwrap();
            let mut x = vec![0.; n];
            x[0] = 1.;
            x[n - 1] = -3.;
            assert_eq!(m.probability(&x), Ok(1. / (1. + 1f64.exp())));
            x[1] = -1e6;
            assert_eq!(m.probability(&x), Ok(1. / (1. + 40f64.exp())));
        }
    }

    #[test]
    fn compares_against_old_and_disallowed_runners_up() {
        let m = model();
        let mut options = [
            candidate("rite", -3., false),
            candidate("right", 2., true),
            candidate("write", 1., false),
        ];
        assert_eq!(m.choose("rite", &options).unwrap().0, "right");
        options[2].1[0] = 1.99;
        assert_eq!(m.choose("rite", &options).unwrap().0, "rite");
        options[2].1[0] = 4.;
        assert_eq!(m.choose("rite", &options).unwrap().0, "rite");
        options[0].1[0] = 5.;
        assert_eq!(m.choose("rite", &options).unwrap().0, "rite");
    }

    #[test]
    fn thresholds_are_inclusive_and_ties_follow_input_order() {
        let mut m = model();
        let mut options = [candidate("right", 0., true), candidate("rite", -1., false)];
        let (_, p, lead) = m.choose("rite", &options).unwrap();
        m.cut = p;
        m.margin = lead;
        assert_eq!(m.choose("rite", &options).unwrap().0, "right");
        m.cut = p.next_up();
        assert_eq!(m.choose("rite", &options).unwrap().0, "rite");
        m.cut = p;
        m.margin = 0.;
        options[1].1[0] = 0.;
        assert_eq!(m.choose("rite", &options).unwrap(), ("right", 0.5, 0.));
        options.reverse();
        assert_eq!(m.choose("rite", &options).unwrap().0, "rite");
    }

    #[test]
    fn invalid_model_and_slots_are_errors() {
        assert!(Model::new(vec![1.; 71], 0., 0.).is_err());
        assert!(Model::new(vec![1.; 72], f64::NAN, 0.).is_err());
        assert!(Model::new(vec![1.; 72], 0., 1.1).is_err());
        assert!(Model::new(vec![f64::INFINITY; 72], 0., 0.).is_err());
        let m = model();
        let a = candidate("rite", 0., true);
        let b = candidate("right", 1., true);
        assert!(m.choose("rite", &[]).is_err());
        assert!(m.choose("rite", std::slice::from_ref(&a)).is_err());
        assert!(m.choose("rite", &[a.clone(), a.clone()]).is_err());
        assert!(m.choose("write", &[a.clone(), b.clone()]).is_err());
        assert!(
            m.choose("rite", &[a, candidate("foo/bar", 3., true)])
                .is_err()
        );
        assert!(m.probability(&[0.; 73]).is_err());
        assert!(m.probability(&[f64::NAN; 72]).is_err());
    }

    #[test]
    fn streams_scores_and_checks_reference_rows() {
        let m = model();
        let options = [candidate("rite", 0., false), candidate("right", 1., true)];
        let line = serde_json::to_vec(&("rite", &options)).unwrap();
        let mut out = vec![];
        process(&m, line.as_slice(), &mut out, false).unwrap();
        let (word, p, lead): (String, f64, f64) = serde_json::from_slice(&out).unwrap();
        assert_eq!(word, "right");
        let check = |w: &str, prob: f64| {
            let line = serde_json::to_vec(&("rite", &options, w, prob, lead)).unwrap();
            process(&m, line.as_slice(), io::sink(), true)
        };
        assert!(check("right", p).is_ok());
        assert!(check("rite", p).is_err());
        assert!(check("right", p + 1e-5).is_err());
        assert!(process(&m, &[][..], io::sink(), true).is_err());
        assert!(process(&m, line.as_slice(), io::sink(), true).is_err());
    }
}
