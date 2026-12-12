use super::{Composer, Mode, Reading, pinyin};
use crate::text;
use regex::Regex;
use std::{
    collections::{HashMap, HashSet},
    fs,
    sync::LazyLock,
};

pub const TECH: &str =
    "OK Ubuntu libpinyin Linux Windows macOS Android iOS iPhone iPad MacBook Apple
CMake Cargo Python Java JavaScript
TypeScript GitHub GitLab Git Docker Kubernetes Redis PostgreSQL MySQL SQLite
VSCode Firefox Chrome Google Gmail YouTube Telegram Slack Zoom Notion Figma
Excel Word PowerPoint PDF Markdown JSON HTML CSS YAML SQL HTTP HTTPS
WiFi USB GPU CPU NVIDIA CUDA RTX API SDK IDE UI UX Qt GNOME Wayland
IBus Fcitx Rime Bash Shell Terminal React Node Rust Swift Golang Kotlin
WeChat iCloud Photos Web App Bug debug build commit push pull merge
review test meeting email hello world server client package version
download install update cloud office code demo release project video
Teams Bluetooth PyPI pip npm sudo apt vim";
const COLLOCATIONS: &str = "升级 安装 更新 下载 运行 配置 编译 部署 调试 解析 转成 转换 接口 文档 版本 代码 设计 开发 看下 看一下 聊一下";

static NAMES: LazyLock<HashMap<String, &str>> = LazyLock::new(|| {
    TECH.split_whitespace()
        .map(|s| (s.to_ascii_lowercase(), s))
        .collect()
});
static TOKENS: LazyLock<Regex> = LazyLock::new(|| {
    let mut names: Vec<_> = TECH.split_whitespace().collect();
    names.sort_by_key(|s| std::cmp::Reverse(s.len()));
    let long: Vec<_> = names.iter().copied().filter(|s| s.len() >= 4).collect();
    let short: Vec<_> = names
        .iter()
        .copied()
        .filter(|s| s.len() < 4 && s.bytes().any(|c| c.is_ascii_uppercase()))
        .collect();
    Regex::new(&format!(
        "(?:(?i-u:{})|{}|pdf|sql|sdk|rtx|css)[0-9]*|[A-Z][a-zA-Z0-9]*",
        long.join("|"),
        short.join("|")
    ))
    .unwrap()
});

#[derive(Default)]
struct English {
    words: HashSet<String>,
    names: HashSet<String>,
    acronyms: HashSet<String>,
}

static ENGLISH: LazyLock<English> = LazyLock::new(|| {
    let mut dict = English::default();
    let words = fs::read_to_string("/usr/share/dict/american-english").unwrap_or_default();
    for word in words
        .lines()
        .filter(|s| s.len() >= 3 && s.bytes().all(|b| b.is_ascii_alphabetic()))
    {
        if word.bytes().all(|c| c.is_ascii_uppercase()) {
            dict.acronyms.insert(word.to_ascii_lowercase());
        } else if word.len() >= 4 {
            if word.bytes().all(|c| c.is_ascii_lowercase()) {
                dict.words.insert(word.to_owned());
            } else if word.as_bytes()[0].is_ascii_uppercase() {
                dict.names.insert(word.to_ascii_lowercase());
            }
        }
    }
    dict
});

pub(super) fn warmup() {
    LazyLock::force(&ENGLISH);
    LazyLock::force(&TOKENS);
}

pub(super) fn known(lower: &str) -> Option<&'static str> {
    NAMES.get(lower).copied()
}
pub(super) fn english(lower: &str) -> bool {
    ENGLISH.words.contains(lower)
}

fn fragments(raw: &str, best: Option<&Reading>) -> Vec<(bool, String)> {
    let bounds = best
        .filter(|r| r.mode == Mode::Full && r.complete)
        .and_then(|r| pinyin::offsets(raw, r.mode, &r.hint.split_whitespace().collect::<Vec<_>>()));
    let mut spans: Vec<(bool, String)> = vec![];
    let mut end = 0;
    for m in TOKENS.find_iter(raw) {
        if m.len() == 3
            && m.as_str().bytes().all(|b| b.is_ascii_lowercase())
            && best.is_some_and(|r| r.complete)
        {
            continue;
        }
        if bounds
            .as_ref()
            .is_some_and(|b| !b.contains(&m.start()) || !b.contains(&m.end()))
        {
            continue;
        }
        if end < m.start() {
            spans.push((false, raw[end..m.start()].to_owned()));
        }
        if let Some((true, latin)) = spans.last_mut() {
            latin.push_str(m.as_str());
        } else {
            let token = m.as_str();
            let name = token.trim_end_matches(|c: char| c.is_ascii_digit());
            let lower = name.to_ascii_lowercase();
            let canonical = known(&lower).unwrap_or(name);
            let spelling = if name == lower || canonical != lower {
                canonical
            } else {
                name
            };
            spans.push((true, spelling.to_owned() + &token[name.len()..]));
        }
        end = m.end();
    }
    if end > 0 && end < raw.len() {
        spans.push((false, raw[end..].to_owned()));
    }
    spans
}

impl Composer {
    fn mixed(&mut self, pieces: &[(bool, String)]) -> Option<String> {
        let mut result = Vec::<String>::new();
        for (i, (latin, fragment)) in pieces.iter().enumerate() {
            if *latin {
                result.push(fragment.clone());
                continue;
            }
            if !fragment.bytes().any(|c| c.is_ascii_lowercase()) {
                return None;
            }
            let readings = self.readings(fragment, 5);
            let hint = readings
                .first()
                .filter(|r| r.complete)
                .map_or("", |r| r.hint.as_str());
            if let Some(name) = self.personal(fragment, hint).into_iter().next() {
                result.push(name);
                continue;
            }
            let Some(mut best) = readings.first().filter(|r| r.complete) else {
                if i + 1 == pieces.len() && result.iter().any(|s| !s.is_ascii()) {
                    result.push(fragment.clone());
                    break;
                }
                return None;
            };
            if fragment.len() == 4
                && let Some(full) = readings
                    .iter()
                    .find(|r| r.mode == Mode::Full && r.complete && !r.hint.contains(' '))
            {
                best = full;
            }
            let n = best.hint.split_whitespace().count();
            let top = best
                .choices
                .iter()
                .find(|c| {
                    c.text.chars().count() == n
                        && (COLLOCATIONS.split_whitespace().any(|word| word == c.text)
                            || (i + 1 == pieces.len() && c.text == "编程"))
                })
                .unwrap_or(&best.choices[0]);
            result.push(top.text.clone());
        }
        Some(if self.auto_space() {
            text::join(&result)
        } else {
            result.concat()
        })
    }

    pub(super) fn suggest_mixed(
        &mut self,
        raw: &str,
        lower: &str,
        best: Option<&Reading>,
    ) -> Option<String> {
        let exact = best.is_some_and(|r| r.complete);
        self.fragments = fragments(raw, best);
        if let Some(name) = known(lower).filter(|_| raw.len() > 3 || raw != lower || !exact) {
            return Some(
                if raw == lower || name != lower {
                    name
                } else {
                    raw
                }
                .to_owned(),
            );
        }
        if !self.fragments.is_empty() {
            let pieces = std::mem::take(&mut self.fragments);
            let suggestion = self
                .mixed(&pieces)
                .or_else(|| (raw != lower).then(|| raw.to_owned()));
            self.fragments = pieces;
            return suggestion;
        }
        (!exact && english(lower)).then(|| raw.to_owned())
    }

    pub fn starts_literal(&self, ch: char) -> bool {
        if self.transient && ".:/-_@?#=+".contains(ch) {
            return true;
        }
        if self.keys.is_empty() || self.has_prefix() || self.pos != 0 || self.fixed.is_some() {
            return false;
        }
        let raw = self.keys.as_str();
        let ambiguous = self.prefs.mixed && self.learn_hint.is_empty() && !self.personalized;
        match ch {
            '@' | '_' | '/' | '\\' => true,
            ':' => matches!(raw, "http" | "https" | "ftp"),
            '.' => {
                self.choices[0].text.is_ascii()
                    || matches!(
                        raw,
                        "www"
                            | "ftp"
                            | "mail"
                            | "docs"
                            | "api"
                            | "app"
                            | "foo"
                            | "dev"
                            | "localhost"
                    )
                    || ambiguous && (ENGLISH.names.contains(raw) || ENGLISH.acronyms.contains(raw))
            }
            '0'..='9' => ambiguous && ENGLISH.acronyms.contains(raw),
            _ => false,
        }
    }

    pub fn version_digits(&self) -> bool {
        let Some(first) = self.choices.first() else {
            return false;
        };
        if self.fixed.is_some() || !first.contextual.is_empty() {
            return false;
        }
        if self.keys.bytes().any(|b| b.is_ascii_uppercase()) {
            return true;
        }
        if let Some((true, name)) = self.fragments.last()
            && (first.text.ends_with(name)
                || self.personalized && self.choices.iter().any(|c| c.text.ends_with(name)))
        {
            return true;
        }
        first.text.is_ascii() && (self.choices.len() == 1 || first.text != self.raw())
    }
}
