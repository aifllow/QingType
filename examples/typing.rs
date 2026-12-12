use qingyan::{
    config::{self, Settings},
    keyboard::{Composer, PAGE, abbreviate},
};
use std::{
    collections::BTreeMap, env, fs, hint::black_box, os::unix::fs::symlink, process::Command,
    time::Instant,
};

fn press(c: &mut Composer, key: &str) -> Option<String> {
    match key {
        "Down" => c.move_by(1),
        "Page_Down" => c.move_by(PAGE as isize),
        "Page_Up" => c.move_by(-(PAGE as isize)),
        "Return" => {
            let raw = c.raw();
            c.clear();
            return Some(raw);
        }
        "Escape" => c.clear(),
        "space" => return c.select(c.pos),
        "1" | "2" | "3" | "4" | "5" if !c.version_digits() => {
            let index = c.pos / PAGE * PAGE + key.parse::<usize>().unwrap() - 1;
            if let Some(out) = c.select(index) {
                return Some(out);
            }
        }
        _ => c.edit(key),
    }
    if !c.is_empty() {
        black_box(c.view(true));
        black_box(c.version_digits());
        for (i, item) in c.choices.iter().enumerate() {
            black_box(abbreviate(&item.text, if i % PAGE == 0 { 32 } else { 14 }));
        }
    }
    None
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    if env::args().nth(1).as_deref() != Some("--isolated") {
        let tmp = tempfile::tempdir()?;
        let data = tmp.path().join("qingyan");
        fs::create_dir(&data)?;
        for file in ["runtime", "spelling.json"] {
            let path = config::data().join(file);
            if path.exists() {
                symlink(path, data.join(file))?;
            }
        }
        let status = Command::new(env::current_exe()?)
            .arg("--isolated")
            .env("XDG_DATA_HOME", tmp.path())
            .env("XDG_CONFIG_HOME", tmp.path())
            .status()?;
        return if status.success() {
            Ok(())
        } else {
            Err("基准测试失败".into())
        };
    }
    let start = Instant::now();
    let mut c = Composer::new(Settings {
        learn: false,
        ..Settings::default()
    })?;
    println!(
        "启动 {:.3} ms　语境模型 {}",
        start.elapsed().as_secs_f64() * 1e3,
        c.semantic_ready()
    );
    let token = regex::Regex::new("<[^>]+>|.")?;
    let mut groups = BTreeMap::<&str, Vec<u128>>::new();
    let mut passed = 0;
    let mut total = 0;
    press(&mut c, "n");
    press(&mut c, "Escape");
    for trial in 0..5 {
        for line in include_str!("typing.tsv").lines() {
            let fields: Vec<_> = line.split('\t').collect();
            let [group, keys, finish, expected, checks] = fields[..] else {
                panic!("语料格式有误")
            };
            let sequence = token
                .find_iter(keys)
                .map(|m| m.as_str().trim_matches(['<', '>']))
                .chain([finish]);
            c.break_context();
            let mut output = String::new();
            let mut valid = true;
            for (i, k) in sequence.enumerate() {
                let start = Instant::now();
                let out = press(&mut c, k);
                let elapsed = start.elapsed().as_nanos();
                if let Some(out) = out {
                    valid &= k == finish;
                    output.push_str(&out);
                }
                for name in [group, "总体"] {
                    groups.entry(name).or_default().push(elapsed);
                }
                for checkpoint in checks.split_whitespace() {
                    let parts: Vec<_> = checkpoint.split(':').collect();
                    if i + 1 != parts[0].parse::<usize>()? {
                        continue;
                    }
                    let actual = match parts[1] {
                        "raw" => c.raw(),
                        "active" => c.active.as_str().to_owned(),
                        "pos" => c.pos.to_string(),
                        "prefix" => c.prefix(),
                        "keys" => c.keys.clone(),
                        _ => panic!("未知检查项"),
                    };
                    valid &= actual == parts[2];
                }
            }
            total += 1;
            if valid && c.is_empty() && output == expected {
                passed += 1;
            } else if trial == 0 {
                eprintln!("{keys} → {output}，预期 {expected}");
            }
            c.clear();
        }
    }
    println!("通过 {passed}/{total}\n分组\t按键\tP50\tP95\tP99\t最长\t总计 (ms)");
    for (group, mut times) in groups {
        times.sort_unstable();
        let p = |percent: usize| times[(times.len() * percent).div_ceil(100) - 1] as f64 / 1e6;
        println!(
            "{group}\t{}\t{:.4}\t{:.4}\t{:.4}\t{:.4}\t{:.3}",
            times.len(),
            p(50),
            p(95),
            p(99),
            p(100),
            times.iter().sum::<u128>() as f64 / 1e6
        );
    }
    assert_eq!(passed, total);
    let phrases = include_str!("phrases.tsv");
    let mut hits = [0; PAGE];
    for row in phrases.lines() {
        let (keys, target) = row.split_once('\t').unwrap();
        c.clear();
        c.break_context();
        for ch in keys.chars() {
            c.edit(ch.encode_utf8(&mut [0; 4]));
        }
        let rank = c
            .choices
            .iter()
            .take(PAGE)
            .position(|o| o.text.replace(' ', "") == target);
        if let Some(i) = rank {
            hits[i] += 1;
        }
        if rank != Some(0) && env::var_os("QINGYAN_DETAILS").is_some() {
            eprintln!(
                "{keys}\t{target}\t{}\t{}",
                c.choices[0].text,
                rank.map_or(0, |i| i + 1)
            );
        }
    }
    println!(
        "日常与办公（忽略空格）{} 例，首选 {}，前五 {}",
        phrases.lines().count(),
        hits[0],
        hits.iter().sum::<usize>()
    );
    Ok(())
}
