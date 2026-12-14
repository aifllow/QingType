mod contrast;
mod emit;
mod fit;
mod graph;
mod packed;
mod prepare;
mod sequence;
mod student;
use qingyan::convert;
#[path = "../../src/keyboard/ime.rs"]
mod ime;
use std::{
    env, fs,
    io::{self, Read, Write},
    path::Path,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = env::args().skip(1).collect();
    match args.as_slice() {
        [cmd, data, dir, chars, rank, mode @ ..] if cmd == "sequence" && mode.len() <= 1 => {
            sequence::predict(Path::new(data), Path::new(dir), Path::new(chars), Path::new(rank), mode.first().map_or("full", String::as_str))?;
        }
        [cmd, data, folder] if cmd == "contrast-fit" => contrast::train(&fs::read_to_string(data)?, Path::new(folder))?,
        [cmd, data] if cmd == "char-floor" => {
            let predictions=io::read_to_string(io::stdin().lock())?;
            println!("{}",emit::calibrate(&fs::read_to_string(data)?,&predictions)?);
        }
        [cmd, data, dict, folder] if cmd == "char-fit" => {
            emit::train(&fs::read_to_string(data)?, Path::new(dict), Path::new(folder))?
        }
        [cmd, dict, weights, rest @ ..] if cmd == "char-decode" && rest.len() <= 2 => {
            let floor=rest.get(1).map(|n|n.parse::<f32>()).transpose()?;
            emit::predict(Path::new(dict), Path::new(weights), rest.first().map(Path::new),floor)?
        }
        [cmd, data, model, rest @ ..] if cmd == "evaluate" && rest.len() <= 1 => {
            let dev = rest.first().map(fs::read_to_string).transpose()?;
            evaluate(&fs::read_to_string(data)?, Path::new(model), dev.as_deref())?
        }
        [cmd, data, dict, labels, folder] if cmd == "fit" => {
            fit::fit(
                &fs::read_to_string(data)?,
                Path::new(dict),
                &fs::read_to_string(labels)?,
                Path::new(folder),
            )?
        }
        [cmd, dict, exclude] if matches!(cmd.as_str(), "prepare" | "prepare-long") => {
            let limit = if cmd == "prepare" { 12 } else { student::MAX };
            let mut corpus = String::new();
            io::stdin().read_to_string(&mut corpus)?;
            let corpus = convert::simplified(&corpus).ok_or("缺少 OpenCC")?;
            prepare::phrases(Path::new(dict), &corpus, &fs::read_to_string(exclude)?, limit, io::stdout().lock())?;
        }
        [cmd, dir] if cmd == "graph" => graph::run(Path::new(dir))?,
        [cmd] if cmd == "decode" => decode()?,
        _ => return Err("用法　train sequence 样本 词表目录 逐字模型 整句模型 [对照组] | contrast-fit 特征 输出目录 | prepare[-long] 词表目录 排除摘要 | graph 词表目录 | decode | fit 样本 词表目录 教师标注 输出目录 | evaluate 样本 模型 [校准集] | char-floor 验证集 | char-fit 样本 词表目录 输出目录 | char-decode 词表目录 逐字模型 [整句模型 [分差下限]]".into()),
    }
    Ok(())
}

fn decode() -> Result<(), Box<dyn std::error::Error>> {
    let mut model = ime::Sentences::new(4).ok_or("缺少整句模型")?;
    let mut out = io::BufWriter::new(io::stdout().lock());
    for line in io::stdin().lines() {
        let line = line?;
        let mut fields = line.split('\t');
        let (Some(gold), Some(sounds)) = (fields.next(), fields.next()) else {
            return Err("样本缺少注音".into());
        };
        let key = sounds.replace(' ', "'");
        let mut buf = [0; 1024];
        model.clear();
        model.prefetch(&key);
        let words: Vec<_> = model
            .decode(&key, &mut buf)
            .filter(|(w, s)| *s == key && w.len() == gold.len())
            .map(|(w, _)| w)
            .collect();
        if (2..=8).contains(&words.len()) {
            writeln!(out, "{line}\t{}", words.join("|"))?;
        }
    }
    out.flush()?;
    Ok(())
}

struct Vote<'a> {
    gold: &'a str,
    first: &'a str,
    chosen: &'a str,
    gap: f32,
    seen: bool,
    ns: u128,
}

fn harms(gold: &str, first: &str, chosen: &str) -> bool {
    gold.chars()
        .zip(first.chars())
        .zip(chosen.chars())
        .any(|((gold, old), new)| old == gold && new != gold)
}
impl Vote<'_> {
    fn harms(&self) -> bool {
        harms(self.gold, self.first, self.chosen)
    }
}

fn votes<'a>(data: &'a str, student: &student::Student) -> io::Result<Vec<Vote<'a>>> {
    let mut out = Vec::new();
    for line in data.lines() {
        let fields: Vec<_> = line.split('\t').collect();
        let [gold, sound, id, answer] = fields[..] else {
            return Err(io::ErrorKind::InvalidData.into());
        };
        if !id.ends_with('0') {
            continue;
        }
        let words: Vec<_> = answer.split('|').collect();
        let syllables: Vec<_> = sound.split_whitespace().collect();
        let start = std::time::Instant::now();
        let (i, gap) = student.rank(&syllables, &words).unwrap_or((0, 0.));
        let ns = start.elapsed().as_nanos();
        out.push(Vote {
            gold,
            first: words[0],
            chosen: words[i],
            gap,
            seen: words.contains(&gold),
            ns,
        });
    }
    if out.is_empty() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(out)
}

fn evaluate(data: &str, model: &Path, dev: Option<&str>) -> io::Result<()> {
    let student = student::Student::open(model)?;
    let calibration = dev
        .map(|s| votes(s, &student))
        .transpose()?
        .unwrap_or_default();
    let held: std::collections::HashSet<_> = calibration.iter().map(|v| v.gold).collect();
    // Abstain through the largest gap that lost a previously correct character.
    let floor = calibration
        .iter()
        .filter(|v| v.harms())
        .map(|v| v.gap)
        .fold(0., f32::max);
    let rows = votes(data, &student)?;
    if rows.iter().any(|row| held.contains(row.gold)) {
        return Err(io::Error::other("校准集与评测集有重复原句"));
    }
    let mut seen = 0;
    let mut base = 0;
    let mut hits = 0;
    let mut lost = 0;
    let mut harmed = 0;
    let mut times = Vec::new();
    for v in rows {
        let keep = v.gap <= floor;
        let chosen = if keep { v.first } else { v.chosen };
        times.push(v.ns);
        seen += usize::from(v.seen);
        base += usize::from(v.first == v.gold);
        hits += usize::from(chosen == v.gold);
        lost += usize::from(v.first == v.gold && chosen != v.first);
        harmed += usize::from(!keep && v.harms());
    }
    let n = times.len();
    times.sort_unstable();
    println!(
        "校验 {n} 组  候选含正确答案 {seen}  首选 {base} → {hits}  损失 {lost}  新增错字句 {harmed}  分差下限 {floor:.3}  排序 P95 {:.4} ms",
        times[(95 * n).div_ceil(100) - 1] as f64 / 1e6
    );
    Ok(())
}

#[test]
fn training_beam_preserves_ambiguous_rows() {
    let mut model = ime::Sentences::new(4).unwrap();
    let mut buf = [0; 1024];
    for key in ["liu'dian'ban'chu'fa", "ni'hao'shi'jie"] {
        let count = model
            .decode(key, &mut buf)
            .filter(|(_, p)| *p == key)
            .count();
        assert!((2..=8).contains(&count));
    }
}

#[test]
fn a_better_sentence_can_still_lose_a_correct_character() {
    let mut v = Vote {
        gold: "甲乙丙丁",
        first: "甲乙甲甲",
        chosen: "甲甲丙丁",
        gap: 1.,
        seen: true,
        ns: 0,
    };
    assert!(v.harms());
    v.chosen = "甲乙丙甲";
    assert!(!v.harms());
}
