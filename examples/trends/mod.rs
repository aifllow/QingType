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

// 缺整词读音时，必须有相邻词作证，三个字也都不能有异读。
fn inferred<'a>(readings: &str, missing: &Set<&'a str>) -> Map<&'a str, String> {
    if missing.is_empty() {
        return Map::new();
    }
    const MIN: usize = 12;
    const HAN: usize = '字'.len_utf8();
    let neighbors = |w: &'a str| [&w[..2 * HAN], &w[HAN..]];
    let mut sounds = Map::new();
    let mut pairs = Set::new();
    for &word in missing {
        for c in word.chars() {
            sounds
                .entry(c)
                .or_insert_with(Map::<String, Set<&str>>::new);
        }
        pairs.extend(neighbors(word));
    }
    let mut anchors = Set::new();
    for (w, raw, n) in rows(readings) {
        if w.chars().count() != raw.split_whitespace().count() {
            continue;
        }
        if n >= 100 && pairs.contains(w) {
            anchors.insert(w);
        }
        for (c, syllable) in w.chars().zip(raw.split_whitespace()) {
            if let Some(variants) = sounds.get_mut(&c) {
                let examples = variants.entry(super::pinyin(syllable)).or_default();
                if examples.len() < MIN && n > 0 {
                    examples.insert(w);
                }
            }
        }
    }
    let unique = |c| {
        let variants = &sounds[&c];
        let (code, examples) = variants.first_key_value()?;
        (variants.len() == 1 && !code.is_empty() && examples.len() == MIN).then_some(code.as_str())
    };
    missing
        .iter()
        .copied()
        .filter_map(|w| {
            if !neighbors(w).iter().any(|p| anchors.contains(p)) {
                return None;
            }
            let key: String = w.chars().map(unique).collect::<Option<_>>()?;
            (4..=32).contains(&key.len()).then_some((w, key))
        })
        .collect()
}

fn recent_terms(entries: &[Value], year: u16) -> Result<(Map<&str, u16>, Set<&str>)> {
    let chinese = Regex::new(r"^[㐀-鿿]{2,8}$")?;
    let mut recent = Map::new();
    let mut mentions = Map::<_, Map<_, _>>::new();
    for entry in entries {
        let word = entry["t"].as_str().ok_or("缺少词形")?;
        let date = entry["d"].as_str().ok_or("缺少年份")?;
        if date.is_empty() {
            continue;
        }
        let issued = date.parse::<u16>()?;
        if !(year.saturating_sub(2)..=year).contains(&issued)
            || excluded(word)
            || qingyan::text::sensitive(word)
        {
            continue;
        }
        if chinese.is_match(word) && recent.insert(word, issued).is_some() {
            return Err("新词重复，需核对年份".into());
        }
        for tag in entry["tag"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            if tag.chars().count() == 3
                && chinese.is_match(tag)
                && !excluded(tag)
                && !qingyan::text::sensitive(tag)
            {
                mentions.entry(tag).or_default().insert(word, issued);
            }
        }
    }
    let mut tags = Set::new();
    for (tag, titles) in mentions {
        if titles.len() >= 2 && !recent.contains_key(tag) {
            recent.insert(tag, *titles.values().max().unwrap());
            tags.insert(tag);
        }
    }
    Ok((recent, tags))
}

fn select(
    entries: &[Value],
    year: u16,
    readings: &str,
    phrases: &Set<String>,
    public: &Words,
) -> Result<(Words, String)> {
    let (recent, tags) = recent_terms(entries, year)?;
    let mut missing: Set<_> = recent
        .keys()
        .copied()
        .filter(|w| w.chars().count() == 3 && !tags.contains(w))
        .collect();
    let mut codes = Map::<_, Map<String, Option<u32>>>::new();
    for (word, raw, n) in rows(readings) {
        missing.remove(word);
        if recent.contains_key(word)
            && n > 0
            && raw.split_whitespace().count() == word.chars().count()
            && raw.chars().all(|c| c == ' ' || c.is_lowercase())
        {
            let key = reading(word, raw);
            if (4..=32).contains(&key.len()) {
                codes.entry(word).or_default().insert(key, Some(n));
            }
        }
    }
    for (word, key) in inferred(readings, &missing) {
        codes.entry(word).or_default().insert(key, None);
    }
    let mut possible = Map::new();
    let mut collisions = Set::new();
    for (&word, keys) in &codes {
        for key in keys.keys() {
            if possible.insert(key.clone(), word).is_some() {
                collisions.insert(key.clone());
            }
        }
    }
    for (word, raw, _) in rows(readings) {
        let key = reading(word, raw);
        if possible.get(&key).is_some_and(|other| *other != word) {
            collisions.insert(key);
        }
    }
    let mut selected = Words::new();
    let mut report = "词形\t标注年\t全拼\t上游权重\t处理\t来源\n".to_owned();
    for (word, issued) in recent {
        let source = if tags.contains(word) {
            "多条标签"
        } else {
            "词条"
        };
        let Some(keys) = codes.get(word) else {
            writeln!(report, "{word}\t{issued}\t\t\t缺读音\t{source}")?;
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
                let weight = 21 - 10 * (year - issued) as u8 + n.unwrap_or(1).ilog2().min(9) as u8;
                selected.insert(code.clone(), (word.into(), weight));
                "待审"
            };
            let (weight, source) = match n {
                Some(n) => (n.to_string(), source),
                None => (String::new(), "邻词核音"),
            };
            writeln!(
                report,
                "{word}\t{issued}\t{code}\t{weight}\t{action}\t{source}"
            )?;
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
    fn tags_need_two_recent_titles_and_an_exact_reading() {
        let terms = [
            json!({"t":"问答助手","d":"2024","tag":["大模型","大模型","提示词","后训练"]}),
            json!({"t":"文本生成","d":"2025","tag":["提示词","后训练"]}),
            json!({"t":"问答平台","d":"2023","tag":["大模型"]}),
        ];
        let raw = "提示词\ttí shì cí\t64\n大模型\tdà mó xíng\t128";
        let (words, report) = select(&terms, 2026, raw, &Set::new(), &Words::new()).unwrap();
        assert_eq!(
            words,
            Words::from([("tishici".into(), ("提示词".into(), 17))])
        );
        assert!(report.contains("后训练\t2025\t\t\t缺读音\t多条标签"));
    }

    #[test]
    fn partial_readings_need_independent_agreement() {
        let terms = [json!({"t":"后训练","d":"2026"})];
        let pick = |raw: &str| {
            select(&terms, 2026, raw, &Set::new(), &Words::new())
                .unwrap()
                .0
        };
        let mut raw = String::new();
        for c in "衣依医伊仪宜移以已意艺易".chars() {
            writeln!(raw, "后{c}\thòu yi\t1\n训{c}\txùn yi\t1\n练{c}\tliàn yi\t1").unwrap();
        }
        assert!(pick(&raw).is_empty());
        raw.push_str("训练\txùn liàn\t100\n");
        assert_eq!(pick(&raw)["houxunlian"], ("后训练".into(), 21));
        for extra in [
            "后来\thú lái\t1",
            "后训练\thòu xùn\t10",
            "厚训练\thòu xùn liàn\t1",
        ] {
            assert!(pick(&format!("{raw}{extra}")).is_empty());
        }
        assert!(pick(&"训练\txùn liàn\t100\n后天\thòu tiān\t10\n".repeat(20)).is_empty());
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
