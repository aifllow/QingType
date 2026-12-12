mod filter;
mod inputs;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    env, fs,
    path::Path,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
type Words = BTreeMap<String, (String, u8)>;

const DOMAINS: &[(&str, &str, &str, &str)] = &[
    ("technology", "信息技术", "IT", ""),
    ("finance", "金融财经", "caijing", ""),
    ("law", "法律事务", "law", ""),
    ("medical", "临床医学", "medical", "yixue"),
    ("pharmacy", "药品名称", "", "yaopin"),
    ("chemistry", "化学", "", "huaxue"),
    ("automotive", "汽车", "car", ""),
    ("food", "餐饮美食", "food", ""),
    ("animals", "动植物", "animal", "wuzhong"),
    ("idioms", "成语", "chengyu", ""),
    ("places", "地名", "diming", "diming"),
    ("history", "历史与人物", "lishimingren", "mingren"),
];

fn clean(word: &str) -> bool {
    (3..=16).contains(&word.chars().count()) && word.chars().all(|c| ('㐀'..='鿿').contains(&c))
}

fn syllable(s: &str) -> Option<String> {
    let s = s.replace(['ü', 'ǖ', 'ǘ', 'ǚ', 'ǜ'], "v");
    let normalized = glib::normalize(s, glib::NormalizeMode::Default);
    let key: String = normalized
        .chars()
        .filter(|c| !matches!(c, '\u{300}' | '\u{301}' | '\u{304}' | '\u{30c}'))
        .collect();
    ((1..=6).contains(&key.len()) && key.bytes().all(|x| x.is_ascii_lowercase())).then_some(key)
}

fn frequencies(data: &str) -> HashMap<String, u32> {
    let mut words = HashMap::new();
    let fragments = regex::Regex::new(
        r"^(近年来|有关部门|相关部门|一次性|(?:应当|需要|需与|如果|目前|本次|我方|贵方|上述|我认为).*)$",
    ).unwrap();
    for row in data.trim_start_matches('\u{feff}').split(['\r', '\n']) {
        let Some((word, n)) = row.split_once('\t') else {
            continue;
        };
        let word = word.trim();
        if let Ok(n) = n.trim().parse::<u32>()
            && n >= 2
            && !fragments.is_match(word)
            && clean(word)
        {
            let count = words.entry(word.to_string()).or_insert(0);
            *count = (*count).max(n);
        }
    }
    words
}

#[derive(Default)]
struct Readings {
    characters: HashMap<char, HashSet<String>>,
    terms: HashMap<String, HashSet<String>>,
}

impl Readings {
    fn load(dir: &Path, groups: &mut [HashMap<String, u32>]) -> Result<Self> {
        let mut dict = Self::default();
        for row in fs::read_to_string(dir.join("zi.dict.yaml"))?.lines() {
            let mut f = row.split('\t');
            let word = f.next().unwrap();
            if word.chars().count() == 1
                && let Some(s) = f.next().and_then(syllable)
            {
                dict.characters
                    .entry(word.chars().next().unwrap())
                    .or_default()
                    .insert(s);
            }
        }
        let (indexes, patterns): (Vec<_>, Vec<_>) = include_str!("patterns.tsv")
            .lines()
            .map(|line| {
                let (id, rule) = line.split_once('\t').unwrap();
                (DOMAINS.iter().position(|d| d.0 == id).unwrap(), rule)
            })
            .unzip();
        let rules = regex::RegexSet::new(patterns)?;
        let wanted: HashSet<_> = groups.iter().flat_map(|g| g.keys().cloned()).collect();
        for row in fs::read_to_string(dir.join("jichu.dict.yaml"))?.lines() {
            let Some((word, _)) = row.split_once('\t') else {
                continue;
            };
            if !clean(word) {
                continue;
            }
            let hits = rules.matches(word);
            let add = hits.matched_any() && filter::noun(word);
            if (add || wanted.contains(word))
                && let Some(n) = dict.add(row)
                && add
                && n >= 10
            {
                for rule in hits {
                    groups[indexes[rule]]
                        .entry(word.to_string())
                        .or_insert(n.min(512));
                }
            }
        }
        for row in fs::read_to_string(dir.join("duoyin.dict.yaml"))?.lines() {
            dict.add(row);
        }
        Ok(dict)
    }

    fn correct(&mut self) -> Result<()> {
        for line in include_str!("../words/readings.tsv").lines() {
            let (word, key) = line.split_once('\t').ok_or("读音修正格式错误")?;
            let mut endings = HashSet::from([key]);
            for c in word.chars() {
                let sounds = self.characters.get(&c).ok_or("读音修正含未知字")?;
                endings = endings
                    .into_iter()
                    .flat_map(|s| sounds.iter().filter_map(move |sound| s.strip_prefix(sound)))
                    .collect();
            }
            if !endings.contains("") || !clean(word) || !(4..=96).contains(&key.len()) {
                return Err(format!("读音修正与字表不符 · {word}").into());
            }
            self.terms.insert(word.into(), HashSet::from([key.into()]));
        }
        Ok(())
    }

    fn add(&mut self, row: &str) -> Option<u32> {
        let mut fields = row.split('\t');
        let word = fields.next()?;
        let mut chars = word.chars();
        let n = fields.next()?;
        let weight = fields.next()?.parse().ok()?;
        let mut key = String::new();
        for part in n.split_whitespace() {
            let sound = syllable(part)?;
            if !self.characters.get(&chars.next()?)?.contains(&sound) {
                return None;
            }
            key.push_str(&sound);
        }
        if chars.next().is_some() || !(4..=96).contains(&key.len()) {
            return None;
        }
        self.terms.entry(word.into()).or_default().insert(key);
        Some(weight)
    }

    fn lookup(&self, word: &str) -> Option<String> {
        if let Some(keys) = self.terms.get(word) {
            return (keys.len() == 1).then(|| keys.iter().next().unwrap().clone());
        }
        let mut key = String::new();
        for c in word.chars() {
            let readings = self.characters.get(&c)?;
            if readings.len() != 1 {
                return None;
            }
            key += readings.iter().next()?;
        }
        (4..=96).contains(&key.len()).then_some(key)
    }
}

fn select(words: HashMap<String, u32>, dict: &Readings) -> (Words, usize, usize) {
    let mut resolved = BTreeMap::new();
    let mut ambiguous = 0;
    for (word, count) in words {
        let Some(key) = dict.lookup(&word) else {
            ambiguous += 1;
            continue;
        };
        let (first, second, name) = resolved.entry(key).or_insert((0, 0, String::new()));
        if count > *first {
            *second = *first;
            *first = count;
            *name = word;
        } else {
            *second = (*second).max(count);
        }
    }
    let mut clashes = 0;
    let mut ranked: Vec<_> = resolved
        .into_iter()
        .filter_map(|(key, (best, next, name))| {
            if best < next.saturating_mul(4) {
                clashes += 1;
                return None;
            }
            let weight = (1 + best.ilog2() * 10).min(245) as u8;
            Some((best, key, (name, weight)))
        })
        .collect();
    ranked.sort_by_key(|x| std::cmp::Reverse(x.0));
    (
        ranked
            .into_iter()
            .take(30000)
            .map(|(_, k, v)| (k, v))
            .collect(),
        ambiguous,
        clashes,
    )
}

fn output(path: &Path, data: &[u8], check: bool) -> Result<()> {
    if check {
        if fs::read(path)? != data {
            return Err(format!("产物与锁定来源不符 · {}", path.display()).into());
        }
    } else {
        fs::create_dir_all(path.parent().unwrap())?;
        fs::write(path, data)?;
    }
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    let [mode, number, raw, out] = args.as_slice() else {
        return Err("用法　industry build|check|refresh 版本 来源目录 候选目录".into());
    };
    let version: u32 = number.parse()?;
    let (raw, out) = (Path::new(raw), Path::new(out));
    if version == 0 || !matches!(mode.as_str(), "build" | "check" | "refresh") {
        return Err("指令或版本无效".into());
    }
    let check = mode == "check";
    if !check && out.join("catalog.json").exists() {
        return Err("请选择空目录，已有词库保持原样".into());
    }
    let lock = inputs::collect(raw, mode == "refresh")?;
    if mode == "refresh"
        && lock["sha256"] == serde_json::from_str::<Value>(include_str!("sources.json"))?["sha256"]
    {
        println!("上游词表没有变化");
        return Ok(());
    }
    let mut groups = vec![];
    let common: Vec<_> = lock["sha256"]
        .as_object()
        .unwrap()
        .keys()
        .filter(|s| s.ends_with(".dict.yaml"))
        .cloned()
        .collect();
    let mut sources = vec![];
    let mut specialized = vec![];
    for &(_, _, thu, wan) in DOMAINS {
        let mut keys = common.clone();
        let mut words = HashMap::new();
        if !thu.is_empty() {
            let file = format!("THUOCL_{thu}.txt");
            words = frequencies(&fs::read_to_string(raw.join(&file))?);
            keys.push(file);
        }
        let mut terms = String::new();
        if !wan.is_empty() {
            let file = format!("{wan}.dict.yaml");
            terms = fs::read_to_string(raw.join(file))?;
        }
        groups.push(words);
        sources.push(keys);
        specialized.push(terms);
    }
    let mut dict = Readings::load(raw, &mut groups)?;
    for (words, special) in groups.iter_mut().zip(specialized) {
        for row in special.lines() {
            if let Some((word, _)) = row.split_once('\t')
                && clean(word)
                && let Some(n) = dict.add(row)
                && n > 0
            {
                let count = words.entry(word.to_string()).or_default();
                *count = (*count).max(n);
            }
        }
    }
    dict.correct()?;
    let mut catalog = vec![];
    println!("领域\t待选\t读音待核\t同码组\t收录\t字节");
    for ((mut words, keys), &(id, name, ..)) in groups.into_iter().zip(sources).zip(DOMAINS) {
        words.retain(|word, _| filter::suitable(id, word));
        let candidates = words.len();
        let (selected, uncertain, clashes) = select(words, &dict);
        let mut tested = 0;
        for row in include_str!("checks.tsv").lines() {
            let mut cols = row.split('\t');
            if cols.next() != Some(id) {
                continue;
            }
            let key = cols.next().ok_or("检查项缺少拼音")?;
            let target = cols.next().ok_or("检查项缺少目标词")?;
            if selected.get(key).map(|v| v.0.as_str()) != Some(target) {
                return Err(format!("词条检查失败 · {id} · {key} → {target}").into());
            }
            tested += 1;
        }
        if tested < 4 {
            return Err(format!("缺少行业检查项 · {id}").into());
        }
        let rejected: HashSet<_> = include_str!("rejected.tsv")
            .lines()
            .filter_map(|line| line.split_once('\t'))
            .filter(|(domain, _)| *domain == id)
            .flat_map(|(_, words)| words.split_whitespace())
            .collect();
        for (word, _) in selected.values() {
            if rejected.contains(word.as_str()) {
                return Err(format!("已排除的词重新出现 · {name} · {word}").into());
            }
        }
        let count = selected.len();
        let sources: Vec<_> = keys.iter().map(|key| inputs::source(&lock, key)).collect();
        let data = serde_json::to_vec(
            &json!({"version":version,"supplement":selected,"sources":sources}),
        )?;
        if count == 0 || data.len() > 4 * 1024 * 1024 {
            return Err(format!("行业包容量异常 · {id}").into());
        }
        println!(
            "{name}\t{candidates}\t{uncertain}\t{clashes}\t{count}\t{}",
            data.len()
        );
        output(&out.join(id).join(format!("{version}.json")), &data, check)?;
        catalog.push(json!({"id":id,"name":name,"version":version,"count":count,"size":data.len(),"sha256":inputs::digest(&data)}));
    }
    if mode == "refresh" {
        output(
            &out.join("sources.json"),
            &serde_json::to_vec_pretty(&lock)?,
            false,
        )?;
    }
    output(
        &out.join("catalog.json"),
        &serde_json::to_vec_pretty(&catalog)?,
        check,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_and_filter() {
        assert_eq!(syllable("lǜ").as_deref(), Some("lv"));
        assert_eq!(syllable("xiān").as_deref(), Some("xian"));
        assert!(syllable("xi3").is_none());
        let words =
            frequencies("\u{feff}地铁站\t7\r地铁站\t13\r近年来\t200\n正文\t8\n有.符\t4\n风景区\t1");
        assert_eq!(words, HashMap::from([("地铁站".into(), 13)]));
    }

    #[test]
    fn no_guessing() {
        let mut dict = Readings::default();
        dict.characters
            .insert('行', HashSet::from(["hang".into(), "xing".into()]));
        dict.characters
            .insert('政', HashSet::from(["zheng".into()]));
        dict.characters.insert('区', HashSet::from(["qu".into()]));
        assert!(dict.lookup("行政区").is_none());
        assert!(dict.add("行政区\txíng zhèng\t7").is_none());
        assert!(dict.add("行政区\txíng zhèng jū\t7").is_none());
        dict.add("行政区\txíng zhèng qū\t7");
        assert_eq!(dict.lookup("行政区").as_deref(), Some("xingzhengqu"));
        dict.add("行政区\tháng zhèng qū\t7");
        assert!(dict.lookup("行政区").is_none());
    }

    #[test]
    fn competing_readings() {
        let mut dict = Readings::default();
        for word in ["市盈率", "适应率"] {
            dict.terms
                .insert(word.into(), HashSet::from(["shiyinglv".into()]));
        }
        let ranked = |n| {
            select(
                HashMap::from([("市盈率".into(), n), ("适应率".into(), 10)]),
                &dict,
            )
        };
        assert_eq!(ranked(39).2, 1);
        assert!(ranked(39).0.is_empty());
        assert_eq!(ranked(40).0["shiyinglv"].0, "市盈率");
    }
}
