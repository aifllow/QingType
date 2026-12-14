use qingyan::{config::Settings, install, text, voice};
use std::{env, fs, io, path::Path, time::Instant};

pub type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

pub fn context_model(c: &qingyan::keyboard::Composer) -> Result<&'static str> {
    let name = c.semantic_model();
    if env::var_os("QINGTYPE_MSIME").is_some_and(|v| {
        v == "1" && name != Some("MSIME-25M") || v == "8" && name != Some("MSIME-8M")
    }) {
        return Err("实验排序模型未启用，请检查编译特性、处理器和权重".into());
    }
    Ok(name.unwrap_or("关闭"))
}

#[derive(serde::Deserialize)]
pub struct Pack {
    pub id: String,
    pub version: u32,
}

pub fn catalog(dir: &Path) -> Result<Vec<Pack>> {
    let items: Vec<Pack> = serde_json::from_slice(&fs::read(dir.join("catalog.json"))?)?;
    if items.is_empty() {
        return Err("行业词库目录为空".into());
    }
    Ok(items)
}

pub fn load_lexicon() -> Result {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("lexicon/v2");
    let (version, bytes) = install::lexicon::local(&root)?;
    text::lexicon::install(&bytes, version)?;
    assert_eq!(text::lexicon::current().version, version);
    println!("词库 {version}");
    Ok(())
}

pub fn percentile(sorted: &[u128], p: usize) -> f64 {
    sorted[(sorted.len() * p).div_ceil(100) - 1] as f64 / 1e6
}

pub fn rate(count: usize, total: usize) -> String {
    if total == 0 {
        return "无样本".into();
    }
    format!(
        "{:.1}%（{count}/{total}）",
        100. * count as f64 / total as f64
    )
}

pub fn peak(who: libc::c_int) -> io::Result<f64> {
    let mut usage = unsafe { std::mem::zeroed() };
    if unsafe { libc::getrusage(who, &mut usage) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(usage.ru_maxrss as f64 / 1024.)
}

fn replay(prefs: &Settings, file: &Path) -> Result<(String, String, voice::Timing)> {
    let job = voice::replay(prefs, file)?;
    for event in job.events.iter() {
        match event {
            voice::Event::Finished {
                raw,
                text,
                notice,
                timing,
                ..
            } => {
                if !notice.is_empty() {
                    return Err(notice.into());
                }
                return Ok((raw, text, timing));
            }
            voice::Event::Error(e) => return Err(e.into()),
            _ => (),
        }
    }
    Err("回放中断".into())
}

pub fn score(manifest: Option<&Path>, model: &str) -> Result {
    let cases = if let Some(file) = manifest {
        if !matches!(model, "sense" | "qwen06" | "qwen17") || !voice::available(model) {
            return Err("请先安装指定的听写模型".into());
        }
        println!("音频回放　听写设置 {model}");
        fs::read_to_string(file)?
    } else {
        println!("文字纠错　未回放音频");
        concat!(
            include_str!("../../src/voice/punctuation.tsv"),
            "\n",
            include_str!("correction.tsv")
        )
        .to_owned()
    };
    let prefs = Settings {
        asr: model.into(),
        learn: false,
        use_context: false,
        spacing: manifest.is_some(),
        ..Settings::default()
    };
    let mut times = Vec::new();
    let mut latency = Vec::new();
    let (mut received, mut accepted) = (0, 0);
    let (mut clean, mut hits, mut harmed) = (0, 0, 0);
    for (i, line) in cases.lines().enumerate() {
        if line.is_empty() {
            continue;
        }
        let (input, expected) = line
            .split_once('\t')
            .filter(|(a, b)| !a.trim().is_empty() && !b.trim().is_empty())
            .ok_or_else(|| format!("第 {} 行缺少输入或参考稿", i + 1))?;
        let start = Instant::now();
        let (raw, output, timing) = if let Some(file) = manifest {
            replay(&prefs, &file.with_file_name(input))?
        } else {
            (
                input.to_owned(),
                text::smart(&voice::repair(input), &prefs, "", ""),
                voice::Timing::default(),
            )
        };
        times.push(start.elapsed().as_nanos());
        latency.push(u128::from(timing.final_ms) * 1000000);
        received += timing.received;
        accepted += timing.accepted;
        let before = raw == expected;
        let after = output == expected;
        clean += before as usize;
        hits += after as usize;
        harmed += (before && !after) as usize;
        if !after && manifest.is_none() {
            eprintln!("{input} → {output}，预期 {expected}");
        } else if !after {
            eprintln!("第 {} 行与参考稿不符", i + 1);
        }
    }
    let n = times.len();
    if n == 0 {
        return Err("评测清单为空".into());
    }
    times.sort_unstable();
    println!(
        "原文准确率 {}　成稿准确率 {}　误改率 {}",
        rate(clean, n),
        rate(hits, n),
        rate(harmed, clean)
    );
    println!(
        "每句耗时　P50 {:.2} ms　P95 {:.2} ms",
        percentile(&times, 50),
        percentile(&times, 95)
    );
    let rss = peak(libc::RUSAGE_SELF)?;
    println!("进程峰值 RSS {rss:.1} MiB");
    if manifest.is_some() {
        latency.sort_unstable();
        println!(
            "末帧至成稿 P95 {:.0} ms　复听返回 {received} 段，采纳 {accepted} 段",
            percentile(&latency, 95)
        );
        let child = peak(libc::RUSAGE_CHILDREN)?;
        println!("子进程最高峰值 RSS {child:.1} MiB");
        if let Some(path) = env::var_os("QINGTYPE_VOICE_REPORT") {
            let report = serde_json::json!({
                "samples": n,"final_p95_ms":percentile(&latency,95).ceil() as u64, "raw_errors": n - clean, "final_errors": n - hits,
                "false_edits": harmed, "p95_ms": percentile(&times, 95).ceil() as u64,
                "max_process_mib": rss.max(child).ceil() as u64,
            });
            serde_json::to_writer(fs::File::create_new(path)?, &report)?;
        }
    } else {
        assert!(clean > 0 && harmed == 0 && hits == n, "文字纠错回归");
        assert!(rss <= 256., "内存占用超限");
    }
    Ok(())
}
