use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap as Map, BTreeSet as Set},
    env, fs,
    path::Path,
    process::Command,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
type Words = Map<String, (String, u8)>;

mod trends;

#[derive(Deserialize, Serialize)]
struct Source {
    name: String,
    license: String,
    url: String,
    sha256: String,
}

fn read(file: &Path, url: &str, fetch: bool) -> Result<String> {
    if file.exists() || !fetch {
        return Ok(fs::read_to_string(file).map_err(|e| format!("{} · {e}", file.display()))?);
    }
    let download = Command::new("wget")
        .args(["--https-only", "--no-hsts", "-qO-", url])
        .output()?;
    if !download.status.success() {
        return Err(format!("下载失败 · {url}").into());
    }
    let data = String::from_utf8(download.stdout)?;
    fs::write(file, &data)?;
    Ok(data)
}

fn input(root: &Path, key: &str, src: &Source, fetch: bool) -> Result<String> {
    let file = root.join(key);
    let data = if key == "zh" {
        fs::create_dir_all(&file)?;
        let url = src
            .url
            .replace("github.com", "raw.githubusercontent.com")
            .replace("/tree/", "/");
        let mut text = String::new();
        for page in include_str!("words/pages.txt").lines() {
            let name = file.join(page.replace('/', "_"));
            text += page;
            text.push('\0');
            text += &read(&name, &format!("{url}/{page}"), fetch)?;
        }
        text
    } else {
        read(&file, &src.url, fetch)?
    };
    let digest =
        glib::compute_checksum_for_data(glib::ChecksumType::Sha256, data.as_bytes()).unwrap();
    if src.sha256 != digest.as_str() {
        return Err(format!("源文件校验失败 · {key}").into());
    }
    Ok(data)
}

fn excluded(word: &str) -> bool {
    static BLOCKED: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
        let terms = include_str!("words/exclusions.txt")
            .split_whitespace()
            .collect::<Vec<_>>();
        Regex::new(&format!(r"(?i)\A(?:{})\z", terms.join("|"))).unwrap()
    });
    BLOCKED.is_match(word)
}

fn english(data: &str) -> Words {
    let mut words = Words::new();
    for line in data.lines() {
        let mut cols = line.split('\t');
        let word = cols.next().unwrap();
        if !(1..=32).contains(&word.len())
            || !word.bytes().all(|b| b.is_ascii_alphabetic())
            || excluded(word)
        {
            continue;
        }
        let Some(n) = cols.nth(1).and_then(|s| s.parse::<u32>().ok()) else {
            continue;
        };
        let key = word.to_ascii_lowercase();
        let weight = if n >= 13_000 && key == word {
            255
        } else {
            (1.0 + 16.0 * (1.0 + f64::from(n)).log2()).min(248.0) as u8
        };
        let entry = words.entry(key.clone()).or_default();
        if weight > entry.1 || weight == entry.1 && key == word {
            *entry = (word.into(), weight);
        }
    }
    words
}

fn pinyin(s: &str) -> String {
    let s = s.replace(['ü', 'ǖ', 'ǘ', 'ǚ', 'ǜ'], "v");
    glib::normalize(s, glib::NormalizeMode::Default)
        .chars()
        .filter(char::is_ascii_lowercase)
        .collect()
}

fn reading(word: &str, raw: &str) -> String {
    static FIXES: std::sync::LazyLock<Map<&str, &str>> = std::sync::LazyLock::new(|| {
        include_str!("words/readings.tsv")
            .lines()
            .map(|s| s.split_once('\t').unwrap())
            .collect()
    });
    pinyin(FIXES.get(word).copied().unwrap_or(raw))
}

fn supplement(it: &str, readings: &str, base: &Value) -> Words {
    let freq: Map<_, _> = it
        .lines()
        .filter_map(|line| {
            let (word, count) = line.split_once('\t')?;
            let n = count.trim().parse::<u32>().ok()?;
            (n >= 1_000).then_some((word.trim(), n))
        })
        .collect();
    let mut result = Map::new();
    let chinese = Regex::new(r"^[㐀-鿿]{2,16}$").unwrap();
    for (word, rest) in readings.lines().filter_map(|s| s.split_once('\t')) {
        let Some(&n) = freq.get(word) else { continue };
        if !chinese.is_match(word) || excluded(word) {
            continue;
        }
        let key = reading(word, rest.split('\t').next().unwrap());
        if key.len() < 4 || !base["phrases"][&key].is_null() {
            continue;
        }
        let weight = (32.0 + (f64::from(n) / 1000.0).log2() * 25.0).min(248.0) as u8;
        let item = result.entry(key).or_insert((String::new(), 0));
        if item.1 < weight {
            *item = (word.into(), weight);
        }
    }
    result
}

fn languages(data: &str) -> Value {
    let selected = "ActionScript AngelScript AppleScript ArkTS AspectJ AutoHotkey AutoIt AviSynth BitBake CMake COBOL Clojure CodeQL CoffeeScript ColdFusion Cython DTrace DataWeave Dockerfile Elm Erlang GDScript Gnuplot Groovy HiveQL Jsonnet LabVIEW LiveScript MATLAB Makefile Modelica MoonBit NumPy Nushell OCaml OpenCL OpenSCAD PLSQL PLpgSQL PowerShell PureScript QuickBASIC ReScript Scilab Solidity SurrealQL SystemVerilog VBScript Verilog WebAssembly";
    let mut names = Vec::new();
    let mut aliases = Map::new();
    let mut name = "";
    let mut alias = false;
    for line in data.lines() {
        if !line.starts_with(' ') {
            name = line.trim_end_matches(':');
        }
        if line == "  type: programming" && selected.split_whitespace().any(|w| w == name) {
            names.push(name);
        }
        if alias
            && let Some(other) = line.strip_prefix("  - ")
            && names.last() == Some(&name)
            && matches!(other, "surql" | "wasm")
        {
            aliases.insert(other, name);
        }
        if !line.starts_with("  - ") {
            alias = line == "  aliases:";
        }
    }
    json!({"names":names,"cues":["编程","编译器","脚本","程序语言","代码","语法","解释器","源码"],"aliases":aliases})
}

fn prose(markdown: &str) -> String {
    let strip = Regex::new(r"(?s)\x00---\r?\n.*?\r?\n---|<!--.*?-->|\x60{3}.*?\x60{3}|~~~.*?~~~|\x60[^\x60]*\x60|\{\{.*?\}\}|\[[^\]]*\]\([^)]*\)|https?://\S+|<[^>]*>").unwrap();
    strip
        .replace_all(markdown, " ")
        .lines()
        .filter(|s| {
            !s.trim_start().starts_with(['#', '|', '[', '-', '*']) && !s.starts_with("    ")
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn collocations(
    mixed: &str,
    markdown: &str,
    names: &Map<String, String>,
    it: &str,
    base: &Value,
) -> Map<String, Map<String, u8>> {
    let mut result = Map::<String, Map<String, u8>>::new();
    let pair = Regex::new(r"^([A-Za-z]{3,32})([㐀-鿿]{2,8})\t").unwrap();
    for line in mixed.lines() {
        if let Some(m) = pair.captures(line)
            && !qingyan::text::sensitive(&m[2])
            && !excluded(&m[2])
            && let Some(name) = names.get(&m[1].to_ascii_lowercase())
        {
            result
                .entry(name.clone())
                .or_default()
                .insert(m[2].into(), 64);
        }
    }
    let glossary = Regex::new(r#"(?m)(?:title:\s*|text=")([㐀-鿿]{2,6})(?:$|")"#).unwrap();
    let cues: Set<_> = it
        .lines()
        .filter_map(|line| line.split_whitespace().next())
        .chain(
            glossary
                .captures_iter(markdown)
                .map(|m| m.get(1).unwrap().as_str()),
        )
        .chain(
            base["groups"]
                .as_array()
                .unwrap()
                .iter()
                .flat_map(|g| g["cues"].as_array().unwrap())
                .map(|c| c.as_str().unwrap()),
        )
        .filter(|s| s.chars().all(|c| ('㐀'..='鿿').contains(&c)))
        .collect();
    let pattern = Regex::new(r"(?-u:\b)[A-Za-z]{4,32}(?-u:\b)").unwrap();
    let body = prose(markdown);
    let mut counts = Map::<(&str, &str), u32>::new();
    for sentence in body.split(['。', '；', '，', '：', '！', '？']) {
        for m in pattern.find_iter(sentence) {
            let Some(name) = names.get(&m.as_str().to_ascii_lowercase()) else {
                continue;
            };
            for window in [
                qingyan::text::tail(&sentence[..m.start()], 8),
                qingyan::text::head(&sentence[m.end()..], 8),
            ] {
                for (i, _) in window.char_indices() {
                    for n in [18, 15, 12, 9, 6] {
                        if let Some(w) = window.get(i..i + n)
                            && let Some(&cue) = cues.get(w)
                        {
                            *counts.entry((name, cue)).or_default() += 1;
                            break;
                        }
                    }
                }
            }
        }
    }
    for ((name, cue), n) in counts {
        if n >= 2 && !qingyan::text::sensitive(cue) && !excluded(cue) {
            let weight = (n.ilog2() + 1) * 32;
            result
                .entry(name.into())
                .or_default()
                .insert(cue.into(), weight.min(255) as u8);
        }
    }
    result
}

fn main() -> Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("dist/research15");
    let cache = root.join("sources");
    fs::create_dir_all(&cache)?;
    let fetch = env::args().nth(1).as_deref() == Some("--fetch");
    let sources: Map<String, Source> = serde_json::from_str(include_str!("words/sources.json"))?;
    let load = |key: &str| input(&cache, key, &sources[key], fetch);
    let base: Value = serde_json::from_str(include_str!("../lexicon/1.json"))?;
    let mut words = english(&load("en.dict.yaml")?);
    let it = load("it.txt")?;
    let readings = load("pinyin.dict.yaml")?;
    let mut supplement = supplement(&it, &readings, &base);
    let groups = vec![languages(&load("lang.yml")?)];
    let mut names = Map::new();
    for name in base["groups"]
        .as_array()
        .unwrap()
        .iter()
        .chain(&groups)
        .flat_map(|g| g["names"].as_array().unwrap())
        .map(|s| s.as_str().unwrap())
        .chain(qingyan::keyboard::TECH.split_whitespace())
    {
        let key = name.to_ascii_lowercase();
        names.insert(key.clone(), name.to_owned());
        words.entry(key).or_insert((String::new(), 48)).0 = name.to_owned();
    }
    if words.keys().any(|w| excluded(w)) {
        return Err("请核对新增专名".into());
    }
    let collocations = collocations(&load("mixed.dict.yaml")?, &load("zh")?, &names, &it, &base);
    let words: Map<_, _> = words.into_values().collect();
    let trend_source = trends::extend(
        &root,
        fetch,
        &sources["pinyin.dict.yaml"].url,
        &readings,
        &base,
        &mut supplement,
    )?;
    let mut sources: Vec<_> = sources.into_values().collect();
    if let Some(source) = trend_source {
        sources.push(source);
    }
    println!(
        "{} 个检索词，{} 条拼音候选，{} 个专名含搭配",
        words.len(),
        supplement.len(),
        collocations.len()
    );
    let pack = json!({"words":words,"supplement":supplement,"groups":groups,"collocations":collocations,"sources":sources});
    let mut file = tempfile::NamedTempFile::new_in(&root)?;
    serde_json::to_writer(&mut file, &pack)?;
    file.persist(root.join("words.json"))?;
    Ok(())
}

#[test]
fn readings_and_weights() {
    let words = english("word\tword\t25000\nWord\tWord\t1\nA-B\tab\t5\n");
    assert_eq!(words.len(), 1);
    assert_eq!(words["word"], ("word".into(), 255));
    assert_eq!(pinyin("lǜ sè"), "lvse");
    let pairs = supplement(
        "字符\t5000\n支付\t1000\n",
        "支付\tzhī fù\t10\n字符\tzì fú\t8\n",
        &json!({"phrases":{"zhifu":"支付"}}),
    );
    assert_eq!(pairs.len(), 1);
    assert_eq!(pairs["zifu"].0, "字符");
}

#[test]
fn prose_only() {
    let text = "\0---\ntitle: 容器\n---\n<!-- X -->\n[web](https://example.org/a)\n\x60code\x60\n\x60\x60\x60\nY\n\x60\x60\x60\n# 节点\nKubernetes 管理集群。";
    assert_eq!(prose(text).trim(), "Kubernetes 管理集群。");
    let names = Map::from([("kubernetes".into(), "Kubernetes".into())]);
    let base = json!({"groups":[{"cues":["集群"]}]});
    let terms = collocations("", &text.repeat(2), &names, "", &base);
    assert_eq!(terms["Kubernetes"], Map::from([("集群".into(), 64)]));
}

#[test]
fn exclusions_match_whole_words() {
    for word in ["PornHub", "bitches", "BullShit", "sluttish", "色情网站"] {
        assert!(excluded(word));
    }
    for word in [
        "class",
        "assess",
        "Cummings",
        "Lesbos",
        "Docker",
        "dock",
        "cockpit",
        "Nigeria",
        "spice",
        "lesbian",
        "操作符",
        "垃圾回收",
        "死锁",
    ] {
        assert!(!excluded(word));
    }
    let words = english("class\tclass\t200\nasshole\tasshole\t200\n");
    assert_eq!(words.len(), 1);
    assert_eq!(words["class"].0, "class");
    let ch = supplement(
        "成人网站\t2000\n操作符\t3000\n",
        "成人网站\tchéng rén wǎng zhàn\t3\n操作符\tcāo zuò fú\t4\n",
        &json!({"phrases":{}}),
    );
    assert_eq!(ch.len(), 1);
    assert_eq!(ch["caozuofu"].0, "操作符");
}

#[test]
fn reviewed_readings() {
    let words = supplement(
        "重采样\t2000\n系统对\t2000\n",
        "重采样\tzhong cai yang\n系统对\txi tong dui\n",
        &json!({}),
    );
    assert_eq!(words.len(), 1);
    assert_eq!(words["chongcaiyang"].0, "重采样");
}
