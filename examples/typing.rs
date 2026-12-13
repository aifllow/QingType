mod quality;

use qingyan::{
    config::{self, Settings},
    keyboard::{Composer, PAGE, abbreviate, learned_count},
    text, voice,
};
use quality::{Result, percentile, rate};
use std::{
    collections::BTreeMap, env, fs, hint::black_box, os::unix::fs::symlink, path::Path,
    process::Command, time::Instant,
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

fn main() -> Result {
    let args: Vec<_> = env::args().skip(1).collect();
    if args == ["speech-worker"] {
        return Ok(voice::worker()?);
    }
    let Some(root) = env::var_os("QINGYAN_TEST_ROOT") else {
        let tmp = if args == ["--learn"] {
            let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("dist");
            fs::create_dir_all(&path)?;
            tempfile::tempdir_in(path)?
        } else {
            tempfile::tempdir()?
        };
        let data = tmp.path().join("qingyan");
        fs::create_dir(&data)?;
        for file in ["runtime", "spelling.json"] {
            if matches!(
                args.first().map(String::as_str),
                Some("--packs" | "--learn")
            ) {
                break;
            }
            let path = config::data().join(file);
            if path.exists() {
                symlink(path, data.join(file))?;
            }
        }
        let status = Command::new(env::current_exe()?)
            .args(args)
            .env("QINGYAN_TEST_ROOT", tmp.path())
            .env("XDG_DATA_HOME", tmp.path())
            .env("XDG_CONFIG_HOME", tmp.path())
            .env("XDG_CACHE_HOME", tmp.path())
            .status()?;
        return if status.success() {
            Ok(())
        } else {
            Err("基准测试失败".into())
        };
    };
    assert_eq!(config::data(), Path::new(&root).join("qingyan"));
    if let [flag, dir] = args.as_slice()
        && flag == "--packs"
    {
        return packs(Path::new(dir));
    }
    quality::load_lexicon()?;
    match args.as_slice() {
        [flag] if flag == "--learn" => learning(),
        [] => {
            keyboard()?;
            quality::score(None, "sense")
        }
        [flag, file, model] if flag == "--audio" => quality::score(Some(Path::new(file)), model),
        _ => Err(
            "用法　typing [--learn | --packs 目录 | --audio 清单.tsv sense|qwen06|qwen17]".into(),
        ),
    }
}

fn learning() -> Result {
    let open = || {
        Composer::new(Settings {
            learn: true,
            semantic: false,
            ..Default::default()
        })
    };
    assert_eq!(learned_count(), 0);
    let mut c = open()?;
    let mut elapsed = Vec::new();
    let mut writes = Vec::new();
    let mut observer = None;
    let mut version = None;
    for target in ["事件", "时间"].into_iter().cycle().take(8) {
        for _ in 0..64 {
            let pos = rank(&mut c, "shijian", target).expect("缺少候选");
            let start = Instant::now();
            let chosen = c.select(pos);
            let time = start.elapsed().as_nanos();
            elapsed.push(time);
            assert_eq!(chosen.as_deref(), Some(target));
            if observer.is_none() {
                observer = Some(rusqlite::Connection::open_with_flags(
                    config::data().join("choices.json.sqlite3"),
                    rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
                )?);
            }
            let next: i64 =
                observer
                    .as_ref()
                    .unwrap()
                    .query_row("PRAGMA data_version", [], |r| r.get(0))?;
            if version.replace(next) != Some(next) {
                writes.push(time);
            }
        }
        drop(c);
        assert!(learned_count() > 0);
        c = open()?;
        assert_eq!(rank(&mut c, "shijian", target), Some(0));
        assert!(c.personalized);
    }
    assert!((100..elapsed.len()).contains(&writes.len()));
    println!("首次选词 {:.3} ms", elapsed[0] as f64 / 1e6);
    for (label, times) in [("个人选词", &mut elapsed), ("其中写入", &mut writes)] {
        times.sort_unstable();
        let p = |n| percentile(times, n);
        println!(
            "{label} {} 次　P50 {:.3} ms　P95 {:.3} ms　P99 {:.3} ms　最长 {:.3} ms",
            times.len(),
            p(50),
            p(95),
            p(99),
            p(100)
        );
        assert!(p(95) <= 20. && p(99) <= 40., "{label}延迟超限");
    }
    Ok(())
}

fn keyboard() -> Result {
    let start = Instant::now();
    let mut c = Composer::new(Settings {
        learn: false,
        ..Settings::default()
    })?;
    println!(
        "启动 {:.3} ms　语境模型 {}",
        start.elapsed().as_secs_f64() * 1e3,
        quality::context_model(&c)?
    );
    if config::runtime().join("context").exists() && !c.semantic_ready() {
        return Err("语境模型加载失败".into());
    }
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
        let p = |percent| percentile(&times, percent);
        println!(
            "{group}\t{}\t{:.4}\t{:.4}\t{:.4}\t{:.4}\t{:.3}",
            times.len(),
            p(50),
            p(95),
            p(99),
            p(100),
            times.iter().sum::<u128>() as f64 / 1e6
        );
        if group == "总体" {
            assert!(p(95) <= 20. && p(99) <= 40., "按键延迟超限");
        }
    }
    assert!(total > 0);
    assert_eq!(passed, total);
    let limits = if c.semantic_ready() {
        (80, 83)
    } else {
        (75, 80)
    };
    sentences(&mut c, "日常与办公", include_str!("phrases.tsv"), limits);
    sentences(
        &mut c,
        "独立短句",
        include_str!("quality/short.tsv"),
        (30, 38),
    );
    sentences(
        &mut c,
        "整句回归",
        include_str!("quality/general.tsv"),
        (76, 99),
    );
    let lexicon = text::lexicon::current();
    let phrases = lexicon.phrases();
    for (keys, target) in phrases {
        assert_eq!(
            rank(&mut c, keys, target),
            Some(0),
            "{keys} 首选应为 {target}"
        );
    }
    println!("公共词库　首选命中 {} 条", phrases.len());
    Ok(())
}

fn sentences(c: &mut Composer, label: &str, phrases: &str, (first, five): (usize, usize)) {
    let mut hits = [0; PAGE];
    for row in phrases.lines() {
        let (keys, target) = row.split_once('\t').unwrap();
        let rank = rank(c, keys, target);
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
    let count = phrases.lines().count();
    let top_five = hits.iter().sum();
    println!(
        "{label}　首选 {}　前五 {}",
        rate(hits[0], count),
        rate(top_five, count)
    );
    assert!(hits[0] >= first && top_five >= five, "{label}命中率下降");
}

fn rank(c: &mut Composer, keys: &str, target: &str) -> Option<usize> {
    c.clear();
    c.break_context();
    for ch in keys.chars() {
        c.edit(ch.encode_utf8(&mut [0; 4]));
    }
    c.choices
        .iter()
        .take(PAGE)
        .position(|o| o.text.replace(' ', "") == target)
}

fn packs(dir: &Path) -> Result {
    use qingyan::{install::industry, text::lexicon::Supplement};
    #[derive(serde::Deserialize)]
    struct Item {
        id: String,
        version: u32,
    }
    let list: Vec<Item> = serde_json::from_slice(&fs::read(dir.join("catalog.json"))?)?;
    assert!(!list.is_empty());
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("lexicon/v2");
    let (version, bytes) = qingyan::install::lexicon::local(&root)?;
    let (trends, public): (Supplement, Supplement) = text::lexicon::parse(&bytes, version)?
        .supplement
        .into_iter()
        .partition(|(_, (_, weight))| *weight < 32);
    let composer = || {
        Composer::new(Settings {
            learn: false,
            semantic: false,
            ..Default::default()
        })
    };
    let mut baseline = BTreeMap::new();
    let mut previous = 0;
    if !trends.is_empty() {
        let mut control: serde_json::Value = serde_json::from_slice(&bytes)?;
        control["supplement"] = serde_json::to_value(&public)?;
        let copy = config::data().join("lexicon-v2.json");
        serde_json::to_writer(fs::File::create_new(&copy)?, &control)?;
        assert_eq!(text::lexicon::current().version, version);
        let mut c = composer()?;
        for (keys, (target, _)) in &trends {
            previous += usize::from(rank(&mut c, keys, target).is_some());
            baseline.insert(keys.clone(), c.choices[0].text.clone());
        }
        fs::remove_file(copy)?;
    }
    quality::load_lexicon()?;
    let mut c = composer()?;
    let mut elapsed = Vec::new();
    let mut total = 0;
    let mut test = |id: &str, entries: Supplement| {
        let n = entries.len();
        total += n;
        let mut entries: Vec<_> = entries.into_iter().collect();
        entries.sort_unstable();
        let mut first = 0;
        let mut five = 0;
        let samples = if id == "trends" { n } else { n.min(64) };
        for i in 0..samples {
            let (keys, (target, _)) = &entries[(2 * i + 1) * n / (2 * samples)];
            c.clear();
            c.break_context();
            for ch in keys.chars() {
                let start = Instant::now();
                c.edit(ch.encode_utf8(&mut [0; 4]));
                black_box(c.view(true));
                elapsed.push(start.elapsed().as_nanos());
            }
            let index = c.choices.iter().take(PAGE).position(|x| x.text == *target);
            if id == "trends" {
                assert_eq!(c.choices[0].text, baseline[keys], "{keys} 改变了原首选");
            }
            first += usize::from(index == Some(0));
            five += usize::from(index.is_some());
        }
        println!("{id}　{n} 条　首选 {first}/{samples}　前五 {five}/{samples}");
        if id == "trends" {
            println!("新词前五 {previous}/{samples} → {five}/{samples}　首选变化 0");
            assert_eq!(five, samples, "有新词未进入前五");
        }
        assert!(n > 0 && five * 100 >= samples * 95, "{id} 前五命中率过低");
    };
    if !trends.is_empty() {
        test("trends", trends);
    }
    for item in &list {
        industry::install(dir, &item.id)?;
    }
    test("公共词库", public);
    for item in list {
        let file = dir.join(&item.id).join(format!("{}.json", item.version));
        let mut pack: serde_json::Value = serde_json::from_slice(&fs::read(file)?)?;
        test(&item.id, serde_json::from_value(pack["supplement"].take())?);
    }
    elapsed.sort_unstable();
    let p95 = percentile(&elapsed, 95);
    let p99 = percentile(&elapsed, 99);
    let rss = quality::peak(libc::RUSAGE_SELF)?;
    println!(
        "{total} 条　{} 键　P95 {p95:.2} ms　P99 {p99:.2} ms　峰值 RSS {rss:.1} MiB",
        elapsed.len()
    );
    assert!(p95 <= 20. && p99 <= 40. && rss <= 256.);
    drop(c);
    keyboard()?;
    Ok(())
}
