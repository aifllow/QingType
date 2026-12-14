mod fit;
mod graph;
mod prepare;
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
        [cmd, data, model] if cmd == "evaluate" => {
            evaluate(&fs::read_to_string(data)?, Path::new(model))?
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
        _ => return Err("用法　train prepare[-long] 词表目录 排除摘要 | graph 词表目录 | decode | fit 样本 词表目录 教师标注 输出目录 | evaluate 样本 模型".into()),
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

fn evaluate(data: &str, model: &Path) -> io::Result<()> {
    let student = student::Student::open(model)?;
    let mut seen = 0;
    let mut base = 0;
    let mut hits = 0;
    let mut lost = 0;
    let mut times = Vec::new();
    for line in data.lines() {
        let row: Vec<_> = line.split('\t').collect();
        let [gold, sound, id, answer] = row[..] else {
            return Err(io::ErrorKind::InvalidData.into());
        };
        if !id.ends_with('0') {
            continue;
        }
        let words: Vec<_> = answer.split('|').collect();
        let syllables: Vec<_> = sound.split_whitespace().collect();
        let start = std::time::Instant::now();
        let i = student.rank(&syllables, &words).unwrap_or(0);
        times.push(start.elapsed().as_nanos());
        seen += usize::from(words.contains(&gold));
        base += usize::from(words[0] == gold);
        hits += usize::from(words[i] == gold);
        lost += usize::from(words[0] == gold && i != 0);
    }
    let n = times.len();
    if n == 0 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    times.sort_unstable();
    println!(
        "校验 {n} 组  候选含正确答案 {seen}  首选 {base} → {hits}  损失 {lost}  排序 P95 {:.4} ms",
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
