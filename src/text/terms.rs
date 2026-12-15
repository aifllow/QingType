use super::{head, rx, table::Table, tail};
use std::{collections::HashMap, fs, sync::LazyLock};

#[derive(Default)]
pub(crate) struct English {
    pub words: Table,
    pub names: Table,
    pub acronyms: Table,
}

pub(crate) static ENGLISH: LazyLock<English> = LazyLock::new(|| {
    let mut dict = English::default();
    let words = fs::read_to_string("/usr/share/dict/american-english").unwrap_or_default();
    for word in words
        .lines()
        .filter(|s| (3..=255).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphabetic()))
    {
        if word.bytes().all(|c| c.is_ascii_uppercase()) {
            dict.acronyms.push(&word.to_ascii_lowercase(), "", 0);
        } else if word.len() >= 4 {
            if word.bytes().all(|c| c.is_ascii_lowercase()) {
                dict.words.push(word, "", 0);
            } else if word.as_bytes()[0].is_ascii_uppercase() {
                dict.names.push(&word.to_ascii_lowercase(), "", 0);
            }
        }
    }
    dict.acronyms.index();
    dict.names.index_sorted();
    dict.words.index_sorted();
    dict
});

pub(crate) fn established(lower: &str) -> bool {
    ENGLISH.words.contains(lower) || ENGLISH.names.contains(lower)
}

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

pub(crate) fn spoken_aliases() -> &'static regex::Regex {
    rx!(r"乌[班邦本布斑]图|乌班兔|(?:青年|[轻清青][岩颜盐]|[清青]言)的?输入法")
}

pub fn protected_english(word: &str, reserved: &[&str]) -> bool {
    custom(word, reserved)
        || rx!(r"^(?:no|not|never|cannot|without|none|today|tomorrow|yesterday|zero|one|two|three|four|five|six|seven|eight|nine|ten|eleven|twelve|\w+teen|twenty|thirty|forty|fifty|sixty|seventy|eighty|ninety|hundred|thousand|million|billion|trillion)$").is_match(word)
}

pub(crate) fn custom(word: &str, reserved: &[&str]) -> bool {
    reserved.iter().any(|name| {
        name.eq_ignore_ascii_case(word)
            || english()
                .find_iter(name)
                .any(|part| part.as_str().eq_ignore_ascii_case(word))
    })
}

pub(crate) fn literal(text: &str, m: regex::Match<'_>) -> bool {
    let left = &text[..m.start()];
    let right = head(&text[m.end()..], 20);
    literal_parts(left, right)
}

pub(crate) fn protected_edge(text: &str, before: &str, after: &str) -> bool {
    if before.is_empty() && after.is_empty() {
        return false;
    }
    super::literal_context(before, after)
        || [english(), spoken_aliases()].iter().any(|pattern| {
            let mut tokens = pattern.find_iter(text);
            let Some(first) = tokens.next() else {
                return false;
            };
            let last = tokens.last().unwrap_or(first);
            (!before.is_empty()
                && literal_parts(
                    &format!("{}{}", tail(before, 48), &text[..first.start()]),
                    "",
                ))
                || (!after.is_empty()
                    && literal_parts("", &format!("{}{}", &text[last.end()..], head(after, 20))))
        })
}

pub(super) fn literal_parts(left: &str, right: &str) -> bool {
    if super::sensitive(tail(left, 48))
        || super::sensitive(
            right
                .split(['，', '。', '！', '？', ',', ';', '；'])
                .next()
                .unwrap(),
        )
    {
        return true;
    }
    let quoted = left.matches('`').count() % 2 == 1
        || left.rsplit('\n').next().unwrap().matches('"').count() % 2 == 1
        || left
            .rfind(['“', '”', '「', '」', '『', '』', '‘', '’'])
            .is_some_and(|i| left[i..].starts_with(['“', '「', '『', '‘']));
    quoted
        || rx!(r"[a-zA-Z0-9_./\\@#$=:+%&?'\-]$|(?:(?:变量|字段|参数|函数|命令)名?|(?:文件夹?|设备|用户|登录|仓库|应用|项目|品牌|接口|域)名|标识符|[账帐][户号]|(?:^|[^a-zA-Z0-9_])(?i:id|username|login|account)|名字|昵称|网名|叫做?|名为|命名为|缩写|识别成|误写成|写作|不是|代码(?:是|为)|拼写|拼法|就写|原样(?:输入|保留|写)|原文|终端输入|不要(?:修改|改动?|把)|别改|保留) *(?:是|为)? *[:：=]? *$").is_match(tail(left, 24))
        || rx!(r#"^([/\\@=(\x60”」』’"']|[.?#][A-Za-z0-9_]|:[0-9])|^ *(?:这个词?|被|的 *)?(?:识别(?:为|成|错)|拼错|听错|写错|名字|变量|用户名|登录名|文件名|仓库名|项目名|应用名|[账帐][户号]|拼法|拼写|读音|域名|这几个字|留在引号|原样保留|(?:不要|别)改|改成|改为)"#).is_match(right)
}

pub(crate) fn sound(word: &str) -> Vec<u8> {
    let mut key = Vec::new();
    for (i, c) in word.bytes().enumerate() {
        let consonant = match c {
            b'a' | b'e' | b'i' | b'o' | b'u' | b'y' if i > 0 => continue,
            b'g' | b'k' | b'q' => b'c',
            b'p' => b'b',
            b't' => b'd',
            b'v' => b'f',
            b'z' => b's',
            c => c,
        };
        if key.last() != Some(&consonant) {
            key.push(consonant);
        }
    }
    key
}

pub(crate) fn near(word: &str, name: &str) -> bool {
    similarity(word, name) > 0
}

pub(super) fn similarity(word: &str, name: &str) -> u8 {
    if word.len() < 4
        || name.len() < 5
        || word.len().abs_diff(name.len()) > 2
        || !word.bytes().all(|c| c.is_ascii_alphabetic())
        || !name.bytes().all(|c| c.is_ascii_alphabetic())
    {
        return 0;
    }
    let a = word.to_ascii_lowercase();
    let b = name.to_ascii_lowercase();
    let sounds_alike = a[a.len() - 2..] == b[b.len() - 2..] && {
        let key = sound(&a);
        key.len() >= 3 && key == sound(&b)
    };
    2 * u8::from(one_edit(&a, &b)) + u8::from(sounds_alike)
}

pub(crate) fn one_edit(a: &str, b: &str) -> bool {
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

pub(crate) fn brand(name: &str) -> bool {
    name.len() >= 4
        && name.bytes().skip(1).any(|b| b.is_ascii_uppercase())
        && name.bytes().any(|b| b.is_ascii_lowercase())
}

pub(crate) fn resolve(
    text: String,
    protected: &[&str],
    before: &str,
    after: &str,
    learn: bool,
) -> String {
    let lexicon = super::lexicon::current();
    let reserved = |word: &str| custom(word, protected);
    let before = tail(before, 48);
    let start = before.len();
    let finish = start + text.len();
    let full = format!("{before}{text}{}", head(after, 48));
    let mut tokens = english()
        .find_iter(&full)
        .filter(|m| m.start() >= start && m.end() <= finish)
        .peekable();
    let mut out = String::new();
    let mut end = start;
    while let Some(m) = tokens.next() {
        let word = m.as_str();
        if literal(&full, m)
            || reserved(word)
            || word.len() > 32
            || !word.bytes().all(|c| c.is_ascii_alphabetic())
        {
            continue;
        }
        let infer = |lower: &str, stop: usize| {
            let boundary = [
                '。', '！', '？', '，', '；', '、', '\n', ',', '!', '?', ';', '.',
            ];
            let left = &full[..m.start()];
            let right = &full[stop..];
            let l = tail(left, 16)
                .rsplit(boundary)
                .next()
                .unwrap()
                .to_ascii_lowercase();
            let r = head(right, 16)
                .split(boundary)
                .next()
                .unwrap()
                .to_ascii_lowercase();
            lexicon.infer(lower, &l, &r).or_else(|| {
                let name = lexicon.canonical(lower)?;
                (brand(name)
                    && !ENGLISH.words.contains(lower)
                    && (stop == m.end() || !ENGLISH.words.contains(&word.to_ascii_lowercase()))
                    && (l.chars().chain(r.chars()).any(super::han)
                        || full
                            .trim_end_matches(['。', '！', '？'])
                            .trim()
                            .eq_ignore_ascii_case(lower)))
                .then_some(name)
            })
        };
        let personal = learn
            .then(|| {
                super::habits::preferred(word, &full[..m.start()], &full[m.end()..], protected)
            })
            .flatten();
        let pair = tokens.peek().and_then(|&n| {
            if !full[m.end()..n.start()].chars().all(|c| c == ' ')
                || n.len() + word.len() > 32
                || literal(&full, n)
                || reserved(n.as_str())
                || reserved(&full[m.start()..n.end()])
            {
                return None;
            }
            let joined = format!("{word}{}", n.as_str()).to_ascii_lowercase();
            let name = infer(&joined, n.end())?;
            let split = lexicon.alias(&joined).is_some()
                || name.char_indices().skip(2).any(|(i, ch)| {
                    ch.is_ascii_uppercase()
                        && (name[i..].eq_ignore_ascii_case(n.as_str())
                            || name[..i].eq_ignore_ascii_case(word))
                });
            split.then_some((name, n.end()))
        });
        let (name, stop) = if let Some((ref name, 2..)) = personal {
            (name.as_str(), m.end())
        } else if let Some(pair) = pair {
            tokens.next();
            pair
        } else if let Some(name) = infer(&word.to_ascii_lowercase(), m.end())
            && name != word
        {
            (name, m.end())
        } else {
            continue;
        };
        out.push_str(&full[end..m.start()]);
        out.push_str(name);
        end = stop;
    }
    if end == start {
        return text;
    }
    out.push_str(&full[end..finish]);
    out
}
