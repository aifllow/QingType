//! Measure exact output from one Space on a two-column code<TAB>target file.
//! Each row starts with empty context. No personal data or installed packs are loaded.
//! Extra assets are loaded only when requested. See `ready --help`.
#[allow(dead_code)]
mod quality;

use qingyan::{
    config::{self, Settings},
    keyboard::{Composer, MAX_KEYS, PAGE, abbreviate},
};
use quality::{Result, peak, percentile, rate};
use std::{
    env, fs,
    hint::black_box,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
    process::Command,
    time::Instant,
};

const USAGE: &str = "ready --check [--context UER目录 --spelling 拼写索引.json]
ready [--full] [--context 语境模型目录] [--spelling 拼写索引.json] [--packs 行业词库目录] [--details] 样本.tsv
样本每行「拼音按键<Tab>目标文本」。默认小鹤优先，--full 全拼优先，均自动识别另一种拼法。
仅加载指定的语境模型和行业包，不读取个人资料。--details 将逐句结果写到标准错误。";

fn main() -> Result {
    let mut args = env::args_os().skip(1).peekable();
    if args.peek().is_some_and(|s| s == "--help" || s == "-h") {
        println!("{USAGE}");
        return Ok(());
    }
    // Set up isolated roots before the engine can open any caches or learning databases.
    if args.peek().ok_or(USAGE)? != "--worker" {
        let dir = tempfile::tempdir()?;
        let root = dir.path().canonicalize()?;
        let mut child = Command::new(env::current_exe()?);
        for key in [
            "HOME",
            "XDG_DATA_HOME",
            "XDG_CONFIG_HOME",
            "XDG_CACHE_HOME",
            "XDG_STATE_HOME",
            "TMPDIR",
        ] {
            child.env(key, &root);
        }
        return if child.arg("--worker").args(args).status()?.success() {
            Ok(())
        } else {
            Err("评测失败".into())
        };
    }
    args.next();
    let mut prefs = Settings {
        learn: false,
        shared_learning: false,
        ..Settings::default()
    };
    let check = args.next_if(|s| s == "--check").is_some();
    if check && (!prefs.semantic || !prefs.correct || prefs.mode != "double") {
        return Err("默认语境选词、拼写建议或优先布局发生变化".into());
    }
    prefs.semantic = false;
    let mut file = None;
    let mut details = false;
    let mut require_uer = false;
    let data = config::data();
    // Refuse to run in an existing profile even if --worker is supplied manually.
    fs::create_dir(&data)?;
    if check && args.peek().is_none() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/quality/ready");
        for (group, mode, count, first, five) in [
            ("full", "double", 120, 67, 97),
            ("xiaohe", "double", 40, 25, 36),
            ("typo", "double", 40, 3, 13),
            ("initials", "double", 40, 0, 0),
            ("initials", "full", 40, 5, 9),
        ] {
            println!("{group} ({mode})");
            prefs.mode = mode.into();
            let input = fs::read_to_string(root.join(format!("{group}.tsv")))?;
            let (n, hits, top, direct) =
                evaluate(&rows(&input)?, prefs.clone(), false, false, &[])?;
            if n != count || hits < first || top < five || direct < first {
                return Err(format!("{group} ({mode}) 样本数或候选命中未通过检查").into());
            }
        }
        return Ok(());
    }
    while let Some(arg) = args.next() {
        if check && !matches!(arg.to_str(), Some("--context" | "--spelling")) {
            return Err(USAGE.into());
        }
        match arg.to_str() {
            Some("--full") => prefs.mode = "full".into(),
            Some("--details") => details = true,
            Some("--long-review") => require_uer = true,
            Some("--context") if !prefs.semantic => {
                let dir = PathBuf::from(args.next().ok_or(USAGE)?).canonicalize()?;
                fs::create_dir(config::runtime())?;
                symlink(dir, config::runtime().join("context"))?;
                prefs.semantic = true;
            }
            Some("--packs") => {
                let dir = PathBuf::from(args.next().ok_or(USAGE)?);
                for pack in quality::catalog(&dir)? {
                    qingyan::install::industry::install(&dir, &pack.id)?;
                }
            }
            Some("--spelling") if !data.join("spelling.json").exists() => {
                let src = PathBuf::from(args.next().ok_or(USAGE)?);
                let bytes = fs::read(src)?;
                let words: std::collections::HashMap<String, u32> = serde_json::from_slice(&bytes)?;
                if words.is_empty() {
                    return Err("指定的拼写索引为空".into());
                }
                fs::write(data.join("spelling.json"), bytes)?;
            }
            Some(s) if s.starts_with('-') => return Err(USAGE.into()),
            _ if file.is_none() => file = Some(PathBuf::from(arg)),
            _ => return Err(USAGE.into()),
        }
    }
    if check {
        if !prefs.semantic || !data.join("spelling.json").is_file() {
            return Err(USAGE.into());
        }
        return messages(prefs);
    }
    if require_uer && !prefs.semantic {
        return Err("长句复核需要 --context".into());
    }
    let input = fs::read_to_string(file.ok_or(USAGE)?)?;
    evaluate(&rows(&input)?, prefs, details, require_uer, &[]).map(|_| ())
}

fn messages(mut prefs: Settings) -> Result {
    // 1.14.1 的逐句底线。1 保持首选，5 保持前五，0 不限定名次。
    const LIMITS: [usize; 24] = [
        1, 5, 5, 5, 0, 1, 5, 0, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 5, 1, 1, 1, 1, 1,
    ];
    for (index, mode) in ["full", "double"].into_iter().enumerate() {
        let cases: Vec<_> = include_str!("quality/ready/messages.tsv")
            .lines()
            .map(|line| {
                let (full, rest) = line.split_once('\t').unwrap();
                let (double, target) = rest.split_once('\t').unwrap();
                ([full, double][index], target)
            })
            .collect();
        prefs.mode = mode.into();
        evaluate(&cases, prefs.clone(), false, true, &LIMITS)?;
    }
    Ok(())
}

fn rows(text: &str) -> Result<Vec<(&str, &str)>> {
    let mut cases = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let Some((keys, target)) = line.split_once('\t').filter(|(keys, target)| {
            keys.starts_with(|c: char| c.is_ascii_alphabetic())
                && keys.len() <= MAX_KEYS
                && keys.bytes().all(|c| c.is_ascii_alphabetic() || c == b'\'')
                && !target.trim().is_empty()
                && !target.contains('\t')
        }) else {
            return Err(format!("第 {} 行不是有效的按键与目标文本", i + 1).into());
        };
        cases.push((keys, target));
    }
    if cases.is_empty() {
        return Err("评测清单为空".into());
    }
    Ok(cases)
}

// Include the preview and candidate formatting in the same way as examples/typing.rs.
fn render(c: &Composer) {
    if !c.is_empty() {
        black_box(c.view(true));
        black_box(c.version_digits());
        for (i, item) in c.choices.iter().enumerate() {
            black_box(abbreviate(&item.text, if i % PAGE == 0 { 32 } else { 14 }));
        }
    }
}

fn reset(c: &mut Composer) {
    c.clear();
    c.break_context();
}

// Replay independently using PageDown and number keys (or arrows and Space).
// On each page pick the longest matching prefix. No backtracking or retyping.
// This measures a scripted selection policy with a known target, not a user's behavior.
fn rescue(c: &mut Composer, keys: &str, target: &str) -> Option<usize> {
    reset(c);
    for ch in keys.chars() {
        c.edit(ch.encode_utf8(&mut [0; 4]));
    }
    let mut actions = 0;
    loop {
        let before = c.keys.len();
        let mut pos = None;
        for page in 0..4 {
            if page != 0 {
                actions += 1;
                c.move_by(PAGE as isize);
                if c.pos / PAGE != page {
                    return None;
                }
            }
            pos = c
                .choices
                .iter()
                .enumerate()
                .skip(page * PAGE)
                .take(PAGE)
                .filter(|(_, item)| {
                    !item.text.is_empty() && target.starts_with(&c.presentation(item))
                })
                .max_by_key(|(_, item)| item.text.len())
                .map(|(i, _)| i);
            if pos.is_some() {
                break;
            }
        }
        let pos = pos?;
        if c.version_digits() {
            // For mixed input the number keys can be literal digits.
            for _ in 0..c.pos.abs_diff(pos) {
                actions += 1;
                c.move_by(if c.pos < pos { 1 } else { -1 });
            }
            if c.pos != pos {
                return None;
            }
        }
        actions += 1;
        if let Some(out) = c.select(pos) {
            return (out == target && c.is_empty()).then_some(actions);
        }
        if c.keys.len() >= before || !target.starts_with(&c.prefix()) {
            return None;
        }
    }
}

// Unicode scalar edit distance counts text changes, not physical key presses.
fn edits(output: &str, target: &str) -> usize {
    let mut costs: Vec<_> = (0..=output.chars().count()).collect();
    for b in target.chars() {
        let mut diagonal = costs[0];
        costs[0] += 1;
        for (i, a) in output.chars().enumerate() {
            let next = (diagonal + usize::from(a != b)).min(1 + costs[i].min(costs[i + 1]));
            diagonal = std::mem::replace(&mut costs[i + 1], next);
        }
    }
    *costs.last().unwrap()
}

fn evaluate(
    cases: &[(&str, &str)],
    prefs: Settings,
    details: bool,
    require_uer: bool,
    limits: &[usize],
) -> Result<(usize, usize, usize, usize)> {
    let n = cases.len();
    if !limits.is_empty() && limits.len() != n {
        return Err("消息样本数量已变化，请复核逐句底线".into());
    }
    quality::load_lexicon()?;
    let start = Instant::now();
    let mut c = Composer::new(prefs)?;
    let review = c.semantic_model() == Some("UER");
    if require_uer && !review {
        return Err("长句复核需要 UER 语境模型".into());
    }
    if c.prefs.semantic && !c.semantic_ready() {
        return Err("指定的语境模型未能加载".into());
    }
    println!(
        "版本 {}　优先 {}　语境模型 {}　长句复核 {}　启动 {:.3} ms",
        env!("CARGO_PKG_VERSION"),
        c.prefs.mode,
        quality::context_model(&c)?,
        if review { "自动" } else { "关" },
        start.elapsed().as_secs_f64() * 1e3
    );
    c.edit("n");
    render(&c);
    let mut times = Vec::new();
    let mut space = Vec::new();
    let (mut first, mut five, mut incomplete, mut changes, mut chars) = (0, 0, 0, 0, 0);
    let mut misses = Vec::new();
    if details {
        // libpinyin can write a diagnostic with no trailing newline to stderr.
        eprintln!("\n行号\t按键\t目标\t首选\t前五名次或零\t实际上屏\t一次成功");
    }
    for (i, &(keys, target)) in cases.iter().enumerate() {
        reset(&mut c);
        for ch in keys.chars() {
            let start = Instant::now();
            c.edit(ch.encode_utf8(&mut [0; 4]));
            render(&c);
            times.push(start.elapsed().as_nanos());
        }
        let rank = c
            .choices
            .iter()
            .take(PAGE)
            .position(|item| item.text == target);
        let top = c
            .choices
            .first()
            .map(|item| item.text.clone())
            .unwrap_or_default();
        first += usize::from(rank == Some(0));
        five += usize::from(rank.is_some());
        let start = Instant::now();
        let result = c.select(c.pos);
        render(&c);
        space.push(start.elapsed().as_nanos());
        let done = c.is_empty() && result.is_some();
        let out = result.as_deref().unwrap_or("");
        let exact = done && out == target;
        if let Some(&limit) = limits.get(i) {
            if !done || out != top {
                return Err(format!("第 {} 条消息首选与上屏不一致", i + 1).into());
            }
            if limit > 0 && rank.is_none_or(|r| r >= limit) {
                return Err(format!("第 {} 条消息「{target}」未进入前 {limit} 名", i + 1).into());
            }
        }
        incomplete += usize::from(!done);
        changes += edits(out, target);
        chars += target.chars().count();
        if !exact {
            misses.push((keys, target));
        }
        if details {
            eprintln!(
                "{}\t{keys}\t{target}\t{top}\t{}\t{out}\t{exact}",
                i + 1,
                rank.map_or(0, |i| i + 1)
            );
        }
    }
    let rework = misses.len();
    println!(
        "首选 {}　前五 {}　一次空格精确上屏 {}",
        rate(first, n),
        rate(five, n),
        rate(n - rework, n)
    );
    println!(
        "需返工 {}　其中未完整上屏 {incomplete}　字符编辑距离 {changes}/{chars}",
        rate(rework, n)
    );
    for (label, mut sample) in [("拼音按键", times), ("空格", space)] {
        sample.sort_unstable();
        let p = |q| percentile(&sample, q);
        println!(
            "{label} {} 次　P50 {:.4} ms　P95 {:.4} ms　P99 {:.4} ms　最长 {:.4} ms",
            sample.len(),
            p(50),
            p(95),
            p(99),
            p(100)
        );
    }
    let mut recovered = 0;
    let mut actions = 0;
    for (keys, target) in misses {
        if let Some(count) = rescue(&mut c, keys, target) {
            recovered += 1;
            actions += count;
        }
    }
    println!(
        "改用候选选词成功 {recovered}/{rework}　成功行翻页和选词共 {actions} 键，比空格多 {} 键　仍未解决 {} 行",
        actions - recovered,
        rework - recovered
    );
    println!("进程峰值 RSS {:.1} MiB", peak(libc::RUSAGE_SELF)?);
    Ok((n, first, five, n - rework))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_targets() {
        assert_eq!(
            rows("xi'an\t西安\r\nwoaiLinux\t我爱 Linux ").unwrap(),
            [("xi'an", "西安"), ("woaiLinux", "我爱 Linux ")]
        );
        for case in ["", "wo\t", "\t我", "wo\t我\t", "拼音\t拼音", "wo1\t我"] {
            assert!(rows(case).is_err());
        }
    }

    #[test]
    fn text_edits() {
        assert_eq!(edits("西安", "西安"), 0);
        assert_eq!(edits("我爱Linux", "我爱 Linux"), 1);
        assert_eq!(edits("电影", "电影票"), 1);
        assert_eq!(edits("新版", "新书"), 1);
        assert_eq!(edits("", "中文"), 2);
        assert_eq!(edits("中文", ""), 2);
    }
}
