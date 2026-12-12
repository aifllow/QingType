use super::{head, rx, tail};
use std::{collections::HashMap, sync::LazyLock};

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

static NAMES: LazyLock<HashMap<String, &str>> = LazyLock::new(|| {
    TECH.split_whitespace()
        .map(|s| (s.to_ascii_lowercase(), s))
        .collect()
});

pub(crate) fn known(word: &str) -> Option<&'static str> {
    if word.bytes().any(|b| b.is_ascii_uppercase()) {
        NAMES.get(&word.to_ascii_lowercase()).copied()
    } else {
        NAMES.get(word).copied()
    }
}

pub(crate) fn english() -> &'static regex::Regex {
    rx!(r"[A-Za-z][A-Za-z0-9_+#-]*")
}

pub(crate) fn custom(word: &str, reserved: &[&str]) -> bool {
    reserved.iter().any(|name| {
        name.eq_ignore_ascii_case(word)
            || name
                .split_whitespace()
                .any(|part| part.eq_ignore_ascii_case(word))
    })
}

pub(crate) fn literal(text: &str, m: regex::Match<'_>) -> bool {
    let left = &text[..m.start()];
    let right = head(&text[m.end()..], 20);
    let quoted = left.matches('`').count() % 2 == 1
        || left.rsplit('\n').next().unwrap().matches('"').count() % 2 == 1
        || left
            .rfind(['“', '”', '「', '」', '『', '』', '‘', '’'])
            .is_some_and(|i| left[i..].starts_with(['“', '「', '『', '‘']));
    quoted || rx!(r"[a-zA-Z0-9_./\\@#$=:+%&?'\-]$|(?:变量|字段|参数|函数|命令|文件名|标识符|用户名|账号|名字|应用名|项目名|仓库名|叫做?|名为|命名为|缩写|识别成|误写成|写作|不是)(?:是|为)? *$").is_match(tail(left,24))
        || rx!(r#"^([/\\@=(\x60”」』’"']|\.[A-Za-z0-9_])|^ *(?:这个词?|被)?(?:识别|拼错|听错|写错|名字|变量)"#).is_match(right)
}

pub(crate) fn near(word: &str, name: &str) -> bool {
    if word.len() < 4
        || name.len() < 5
        || word.len().abs_diff(name.len()) > 2
        || !word.bytes().all(|c| c.is_ascii_alphabetic())
        || !name.bytes().all(|c| c.is_ascii_alphabetic())
    {
        return false;
    }
    let a = word.to_ascii_lowercase();
    let b = name.to_ascii_lowercase();
    if let Some(suffix) = b.strip_prefix("git")
        && !suffix.is_empty()
        && let Some(prefix) = a.strip_suffix(suffix)
        && matches!(prefix, "it" | "kt" | "jt" | "kit" | "jit" | "bit" | "g")
    {
        return true;
    }
    if a.len().abs_diff(b.len()) > 1 {
        return false;
    }
    let i = a.bytes().zip(b.bytes()).take_while(|(x, y)| x == y).count();
    if i == 0 {
        return false;
    }
    if i == a.len().min(b.len()) {
        return a.len() < b.len();
    }
    let (a, b) = (&a[i..], &b[i..]);
    match a.len().cmp(&b.len()) {
        std::cmp::Ordering::Less => a == &b[1..],
        std::cmp::Ordering::Greater => &a[1..] == b,
        std::cmp::Ordering::Equal => {
            a[1..] == b[1..]
                || a.len() > 1
                    && a.as_bytes()[0] == b.as_bytes()[1]
                    && a.as_bytes()[1] == b.as_bytes()[0]
                    && a[2..] == b[2..]
        }
    }
}

fn candidates(left: &str, right: &str) -> &'static [&'static str] {
    let l = tail(left.trim_end(), 16);
    let r = head(right.trim_start(), 16);
    if rx!(r"((推送|提交|同步|托管|上传|合并|推|发布)(代码|项目|仓库)?(到|至|在|上)|从仓库拉取)$").is_match(l)
        || rx!(r"^(上面?|里|中)?(的|查看|管理|克隆|拉取|下载|提交|发布|创建)? *(代码库|仓库|分支|拉取请求|提交记录|开源项目|项目主页|发布页|代码|源码|项目|开源|(?i:release|pull request|issues?|repo)\b)").is_match(r)
    {
        &["GitHub", "GitLab", "Python", "JavaScript", "TypeScript"]
    } else if rx!(r"^的?(编程语言|解释器|编译器|脚本|语法|代码包)").is_match(r)
        || l.ends_with('用') && rx!(r"^来?(开发|编写|实现|重写|写)").is_match(r) {
        &["Python", "JavaScript", "TypeScript", "Kotlin", "Golang", "Swift"]
    } else if rx!(r"^的?(容器|镜像|集群|部署|编排)").is_match(r) {
        &["Docker", "Kubernetes"]
    } else if rx!(r"^的?(操作系统|系统|桌面|发行版|内核)").is_match(r) {
        &["Ubuntu", "Linux", "Windows", "Android", "macOS"]
    } else if rx!(r"^的?(数据库|查询|数据表)").is_match(r) {
        &["PostgreSQL", "MySQL", "SQLite", "Redis"]
    } else {
        &[]
    }
}

fn inferred(word: &str, left: &str, right: &str) -> Option<&'static str> {
    let mut options = candidates(left, right)
        .iter()
        .copied()
        .filter(|name| word.eq_ignore_ascii_case(name) || near(word, name));
    let only = options.next()?;
    options.next().is_none().then_some(only)
}

pub(super) fn resolve(text: String, protected: &[&str]) -> String {
    let reserved = |word: &str| custom(word, protected);
    let mut tokens = english().find_iter(&text).peekable();
    let mut out = String::new();
    let mut end = 0;
    while let Some(m) = tokens.next() {
        let word = m.as_str();
        if literal(&text, m) || reserved(word) || !word.bytes().all(|c| c.is_ascii_alphabetic()) {
            continue;
        }
        let left = &text[..m.start()];
        let right = &text[m.end()..];
        let pair = tokens.peek().and_then(|&n| {
            if !text[m.end()..n.start()].chars().all(|c| c == ' ')
                || literal(&text, n)
                || reserved(n.as_str())
                || reserved(&text[m.start()..n.end()])
            {
                return None;
            }
            let joined = format!("{word}{}", n.as_str());
            let name = inferred(&joined, left, &text[n.end()..])?;
            name.char_indices()
                .skip(2)
                .any(|(i, ch)| {
                    ch.is_ascii_uppercase()
                        && (name[i..].eq_ignore_ascii_case(n.as_str())
                            || name[..i].eq_ignore_ascii_case(word))
                })
                .then_some((name, n.end()))
        });
        let (name, stop) = if let Some(pair) = pair {
            tokens.next();
            pair
        } else if let Some(name) = inferred(word, left, right)
            && name != word
            && known(word).is_none_or(|w| w == name)
        {
            (name, m.end())
        } else {
            continue;
        };
        out.push_str(&text[end..m.start()]);
        out.push_str(name);
        end = stop;
    }
    if end == 0 {
        return text;
    }
    out.push_str(&text[end..]);
    out
}
