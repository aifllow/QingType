use super::{Map, Path, Regex, Result, Set, Source, Value, Words, excluded, fs, input, reading};
use serde::Deserialize;
use std::fmt::Write;

#[derive(Deserialize)]
struct Lock {
    year: u16,
    terms: Source,
}

pub fn extend(
    root: &Path,
    fetch: bool,
    pinyin_url: &str,
    readings: &str,
    base: &Value,
    words: &mut Words,
) -> Result<Option<Source>> {
    let lock: Lock = serde_json::from_str(include_str!("lock.json"))?;
    if lock.year == 0 {
        return Ok(None);
    }
    if fetch
        && !std::process::Command::new("bash")
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .arg("examples/trends/verify-licenses")
            .args([pinyin_url, &lock.terms.url])
            .status()?
            .success()
    {
        return Err("新词授权或署名核验失败".into());
    }
    let data = input(&root.join("sources"), "memes.json", &lock.terms, fetch)?;
    let terms: Value = serde_json::from_str(&data)?;
    let entries = terms["entries"].as_array().ok_or("缺少词条")?;
    if terms["license"] != lock.terms.license
        || terms["attribution"]["required_notice"] != lock.terms.name
        || terms["schema"] != 1
        || terms["count"] != entries.len()
        || entries.is_empty()
    {
        return Err("新词来源格式、许可或署名有变".into());
    }
    let extra: Value = serde_json::from_str(include_str!("../words/entries.json"))?;
    let mut blocked = Set::new();
    for pack in [base, &extra] {
        blocked.extend(pack["phrases"].as_object().unwrap().keys().cloned());
    }
    let (selected, report) = select(entries, lock.year, readings, &blocked, words)?;
    if selected.len() > 512 {
        return Err("新词超过单批上限，请复核词源与筛选范围".into());
    }
    println!("{} 个新词 · 两份词表交叉核对", selected.len());
    words.extend(selected);
    fs::write(root.join("trends.tsv"), report)?;
    Ok(Some(lock.terms))
}

fn rows(data: &str) -> impl Iterator<Item = (&str, &str, u32)> {
    data.lines().filter_map(|line| {
        let mut fields = line.split('\t');
        Some((fields.next()?, fields.next()?, fields.next()?.parse().ok()?))
    })
}

fn select(
    entries: &[Value],
    year: u16,
    readings: &str,
    phrases: &Set<String>,
    public: &Words,
) -> Result<(Words, String)> {
    let chinese = Regex::new(r"^[㐀-鿿]{2,8}$")?;
    let mut recent = Map::new();
    for entry in entries {
        let word = entry["t"].as_str().ok_or("缺少词形")?;
        let date = entry["d"].as_str().ok_or("缺少年份")?;
        if date.is_empty() {
            continue;
        }
        let issued = date.parse::<u16>()?;
        if (year.saturating_sub(2)..=year).contains(&issued)
            && chinese.is_match(word)
            && !excluded(word)
            && !qingyan::text::sensitive(word)
            && recent.insert(word, issued).is_some()
        {
            return Err("新词重复，需核对年份".into());
        }
    }
    let mut codes = Map::<_, Map<String, u32>>::new();
    let mut possible = Map::new();
    for (word, raw, n) in rows(readings) {
        if recent.contains_key(word)
            && n > 0
            && raw.split_whitespace().count() == word.chars().count()
            && raw.chars().all(|c| c == ' ' || c.is_lowercase())
        {
            let key = reading(word, raw);
            if (4..=32).contains(&key.len()) {
                possible.insert(key.clone(), word);
                codes.entry(word).or_default().insert(key, n);
            }
        }
    }
    let mut collisions = Set::new();
    for (word, raw, _) in rows(readings) {
        let key = reading(word, raw);
        if possible.get(&key).is_some_and(|other| *other != word) {
            collisions.insert(key);
        }
    }
    let mut selected = Words::new();
    let mut report = "词形\t标注年\t全拼\t上游权重\t处理\n".to_owned();
    for (word, issued) in recent {
        let Some(keys) = codes.get(word) else {
            writeln!(report, "{word}\t{issued}\t\t\t缺读音")?;
            continue;
        };
        for (code, &n) in keys {
            let action = if keys.len() > 1 {
                "多音"
            } else if phrases.contains(code) || public.contains_key(code) {
                "已有词"
            } else if collisions.contains(code) {
                "同码"
            } else if word.chars().count() != 3 {
                "观察"
            } else {
                let weight = 21 - 10 * (year - issued) as u8 + n.ilog2().min(9) as u8;
                selected.insert(code.clone(), (word.into(), weight));
                "待审"
            };
            writeln!(report, "{word}\t{issued}\t{code}\t{n}\t{action}")?;
        }
    }
    Ok((selected, report))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn age_and_removal() {
        let recent = [json!({"t":"活人感","d":"2026"})];
        let raw = "活人感\thuó rén gǎn\t52";
        let pick = |year, raw| {
            select(&recent, year, raw, &Set::new(), &Words::new())
                .unwrap()
                .0
        };
        for year in 2026..2029 {
            let weight = pick(year, raw)["huorengan"].1;
            assert_eq!(weight, 26 - ((year - 2026) * 10) as u8);
        }
        assert!(pick(2025, raw).is_empty());
        assert!(pick(2029, raw).is_empty());
        assert!(pick(2026, "").is_empty());
    }

    #[test]
    fn keep_short_and_long_terms_out_of_v2() {
        let terms = ["班味", "氛围编程"].map(|t| json!({"t":t,"d":"2025"}));
        let raw = "班味\tbān wèi\t62\n氛围编程\tfēn wéi biān chéng\t90";
        let (chosen, report) = select(&terms, 2026, raw, &Set::new(), &Words::new()).unwrap();
        assert!(chosen.is_empty());
        assert_eq!(report.matches("观察").count(), 2);
    }

    #[test]
    fn uncertain_or_conflicting() {
        let words = [
            "活人感",
            "火人感",
            "养龙虾",
            "新词表",
            "新帐号",
            "主理人",
            "音乐会",
        ];
        let terms = words.map(|t| json!({"t":t,"d":"2026"}));
        let raw = "活人感\thuó rén gǎn\t52\n火人感\thuǒ rén gǎn\t5\n养龙虾\tyǎng lóng xiā\t6\n新词表\txīn cí\t5\n新帐号\txīn zhàng hào\t5\n主理人\tzhǔ lǐ rén\t6\n音乐会\tyīn yuè huì\t9\n音乐会\tyīn lè huì\t7\n";
        let reserved = Set::from(["yanglongxia".to_string()]);
        let public = Words::from([("zhuliren".into(), ("助理人".into(), 84))]);
        let (chosen, report) = select(&terms, 2026, raw, &reserved, &public).unwrap();
        assert!(chosen.is_empty());
        assert_eq!(report.matches("同码").count(), 2);
        assert!(report.contains("多音"));
        assert_eq!(report.matches("已有词").count(), 2);
        assert!(!report.contains("新帐号"));
    }
}
