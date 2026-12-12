use qingyan::{
    config::Settings,
    install,
    text::{
        lexicon,
        rank::{Features, Model},
    },
    voice::corpus::Sample,
};
use serde_json::json;
use std::{
    collections::HashSet,
    env, fs,
    io::{BufRead, BufReader},
    path::Path,
    process::Command,
};

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;
type Rows = Vec<(Sample, Vec<String>)>;

fn words(s: &str) -> Vec<String> {
    s.split(|c: char| !c.is_ascii_alphabetic())
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase)
        .collect()
}

fn lcs(reference: &[String], output: &[String]) -> usize {
    let mut row = vec![0; reference.len() + 1];
    for word in output {
        let mut above = 0;
        for (i, target) in reference.iter().enumerate() {
            let prev = row[i + 1];
            row[i + 1] = if target == word {
                above + 1
            } else {
                row[i].max(prev)
            };
            above = prev;
        }
    }
    row[reference.len()]
}

fn read(split: &str, p: &Settings) -> Result<Rows> {
    let total = match split {
        "train" => 2739,
        "validation" => 213,
        "test" => 373,
        "tai" => 20,
        "aishell" => 40,
        "zh" => 655,
        _ => return Err("未知数据集".into()),
    };
    let mut input = BufReader::new(fs::File::open(format!("raw/{split}.jsonl"))?);
    let mut rows = Vec::new();
    let data = fs::read_to_string(format!("corpus/{split}.tsv"))?;
    for line in data.lines() {
        let reference = words(line.split('\t').nth(3).ok_or("缺少参考稿")?);
        rows.push((Sample::read(&mut input, p)?, reference));
    }
    if rows.len() != total || !input.fill_buf()?.is_empty() {
        return Err("语料与回放数量不一致".into());
    }
    Ok(rows)
}

fn train(rows: &Rows) -> Result<Model> {
    let mut examples = vec![];
    let mut hits = 0;
    for (sample, reference) in rows {
        if sample.decisions.is_empty() {
            continue;
        }
        let before = lcs(reference, &words(&sample.draft));
        for d in &sample.decisions {
            for item in &d.options {
                let mut draft = sample.draft.clone();
                draft.replace_range(d.range.clone(), &item.name);
                let gain = lcs(reference, &words(&draft)) > before;
                hits += usize::from(gain);
                examples.push((item.features, f32::from(gain)));
            }
        }
    }
    println!("训练对 {}，正例 {hits}", examples.len());
    if hits < 10 || hits == examples.len() {
        return Err("训练对不足".into());
    }
    let mut model = Model {
        weights: Features::default(),
        threshold: 0.,
        margin: 0.,
    };
    for _ in 0..600 {
        let mut gradient = Features::default();
        for (x, y) in &examples {
            let delta = y - 1. / (1. + (-model.score(x)).exp());
            for (g, v) in gradient.iter_mut().zip(x) {
                *g += delta * v
            }
        }
        for (w, g) in model.weights.iter_mut().zip(gradient) {
            *w += 1.5 * (g - 0.2 * *w) / examples.len() as f32;
        }
    }
    Ok(model)
}

fn dictionary(s: &Sample) -> String {
    let mut out = s.draft.clone();
    for d in s.decisions.iter().rev() {
        let mut choices = d.options.iter().filter(|c| c.features[3] > 0.);
        if let Some(first) = choices.next()
            && choices.next().is_none()
        {
            out.replace_range(d.range.clone(), &first.name);
        }
    }
    out
}

#[derive(Default, Debug, serde::Serialize)]
struct Report {
    samples: usize,
    reference: usize,
    raw: usize,
    base: usize,
    base_predicted: usize,
    dictionary: usize,
    hits: usize,
    predicted: usize,
    changed: usize,
    improved: usize,
    lost: usize,
    unchanged_score: usize,
    unseen: usize,
    unseen_hits: usize,
    missing: usize,
    clean: usize,
    exact: usize,
    damaged: usize,
}

fn score(rows: &Rows, m: &Model, p: &Settings, seen: &HashSet<String>) -> Report {
    let mut r = Report::default();
    for (s, reference) in rows {
        let base = s.result(None, p);
        let result = s.result(Some(m), p);
        let original = words(&base);
        let before = lcs(reference, &original);
        let after = words(&result);
        let hits = lcs(reference, &after);
        r.samples += 1;
        r.reference += reference.len();
        r.raw += lcs(reference, &words(&s.raw));
        r.base += before;
        r.base_predicted += original.len();
        r.dictionary += lcs(reference, &words(&Sample::finish(&dictionary(s), p)));
        r.hits += hits;
        r.predicted += after.len();
        let clean = original == *reference;
        r.exact += usize::from(after == *reference);
        r.clean += usize::from(clean);
        r.damaged += usize::from(clean && after != *reference);
        if base != result {
            r.changed += 1;
            r.improved += usize::from(hits > before);
            r.unchanged_score += usize::from(hits == before);
            r.lost += before.saturating_sub(hits);
        }
        r.missing += usize::from(!reference.is_empty() && after.is_empty());
        let unseen: Vec<_> = reference
            .iter()
            .filter(|w| !seen.contains(*w))
            .cloned()
            .collect();
        r.unseen += unseen.len();
        r.unseen_hits += lcs(&unseen, &after);
    }
    r
}

fn calibrate(mut m: Model, rows: &Rows, p: &Settings) -> Model {
    let cases: Rows = rows
        .iter()
        .filter(|(s, _)| !s.decisions.is_empty())
        .map(|(s, r)| (s.clone(), r.clone()))
        .collect();
    let mut best = (i64::MIN, 0., 0.);
    for threshold in [0.5, 1., 1.5, 2., 3., 4., 6., 10., 20.] {
        for margin in [0.5, 1., 1.5, 2.] {
            m.threshold = threshold;
            m.margin = margin;
            let report = score(&cases, &m, p, &HashSet::new());
            let merit = report.hits as i64 * 3 - report.unchanged_score as i64;
            if report.lost == 0 && report.damaged == 0 && merit > best.0 {
                best = (merit, threshold, margin)
            }
        }
    }
    assert_ne!(best.0, i64::MIN, "验证集退化");
    m.threshold = best.1;
    m.margin = best.2;
    m
}

fn main() -> Result {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    if env::var_os("QINGTYPE_ISOLATED").is_none() {
        let temp = tempfile::tempdir()?;
        let status = Command::new(env::current_exe()?)
            .args(env::args().skip(1))
            .env("QINGTYPE_ISOLATED", temp.path())
            .env("XDG_DATA_HOME", temp.path())
            .env("XDG_CONFIG_HOME", temp.path())
            .status()?;
        return if status.success() {
            Ok(())
        } else {
            Err("评测失败".into())
        };
    }
    assert_eq!(
        env::var_os("QINGTYPE_ISOLATED"),
        env::var_os("XDG_DATA_HOME")
    );
    let (version, bytes) = install::lexicon::local(&root.join("lexicon/v2"))?;
    let pack = lexicon::parse(&bytes, version)?;
    lexicon::install(&bytes, version)?;
    env::set_current_dir(root.join("dist/research15"))?;
    let p = Settings {
        learn: false,
        use_context: false,
        ..Default::default()
    };
    let seen: HashSet<_> = fs::read_to_string("corpus/train.tsv")?
        .lines()
        .flat_map(|l| words(l.split('\t').nth(3).unwrap()))
        .collect();
    let args: Vec<_> = env::args().skip(1).collect();
    if args == ["fit"] {
        let train_set = read("train", &p)?;
        let validation = read("validation", &p)?;
        let model = calibrate(train(&train_set)?, &validation, &p);
        println!("验证 {:?}", score(&validation, &model, &p, &seen));
        let files = include_str!("corpus/fetch")
            .lines()
            .filter(|s| {
                s.contains(".parquet")
                    && (s.contains("main/train-") || s.contains("main/validation-"))
            })
            .collect::<Vec<_>>();
        assert_eq!(files.len(), 4);
        let digest = glib::compute_checksum_for_data(
            glib::ChecksumType::Sha256,
            files.join("\n").as_bytes(),
        )
        .unwrap();
        let source = json!({"name":"CAiRE · ASCEND · train + validation","url":"https://huggingface.co/datasets/CAiRE/ASCEND/tree/737e9800ae31be9932ba8464c80366559bd28424","license":"CC-BY-SA-4.0","sha256":digest.as_str()});
        fs::write(
            "model.json",
            serde_json::to_vec_pretty(&json!({"model":model,"source":source}))?,
        )?;
    } else {
        let model = pack.model.as_ref().ok_or("缺少排序模型")?;
        for split in args {
            let data = read(&split, &p)?;
            let report = score(&data, model, &p, &seen);
            println!("{split} {report:?}");
            fs::write(format!("{split}.json"), serde_json::to_vec_pretty(&report)?)?;
            if report.lost > 0
                || report.damaged > 0
                || report.hits < report.base
                || report.predicted - report.hits > report.base_predicted - report.base
                || (matches!(split.as_str(), "zh" | "aishell") && report.changed != 0)
            {
                return Err("纠错回归".into());
            }
        }
    }
    Ok(())
}
