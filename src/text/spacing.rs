use super::{han, head, rx, tail};

const MARKS: &str = "，。！？、：；“”‘’《》【】（）「」";
fn compound(token: &str, next: Option<char>) -> bool {
    let suffix = match token {
        "A" => "股座面班",
        "B" => "站股座面班超",
        "C" | "D" => "盘座",
        "U" => "盘",
        "X" => "光",
        "K" => "歌",
        "P" => "图",
        "T" => "恤",
        _ => return false,
    };
    next.is_some_and(|c| suffix.contains(c))
}
fn unit(c: char) -> bool {
    "秒分时天年月日点元度个倍米克斤次万亿".contains(c)
}
fn terms() -> &'static regex::Regex {
    rx!(r"(?:\.NET|[A-Za-z0-9]+(?:[-.'’][A-Za-z0-9]+)*)(?:\+\+|#)?")
}
fn letters(s: &str) -> bool {
    s.bytes().any(|b| b.is_ascii_alphabetic())
}
fn version(s: &str) -> bool {
    rx!(r"^[0-9]+(?:\.[0-9]+){1,3}$").is_match(s)
}
fn literal(s: &str) -> bool {
    rx!(r"(?i)[/\\_@=\x60<>{}\[\]$]|(?:^|[^C])#|[a-z0-9]\(|\.(?:中国|公司|网络)|(?:[a-z0-9-]\.net|\.(?:com|org|cn|edu|gov|io|dev|app|me|ai|xyz|test|co|local|py|cpp|h|md|txt|json|png|jpe?g|pdf|docx?|xlsx?|zip|html?|sh))(?:[^a-z]|$)").is_match(s)
}
fn boundary(c: char) -> bool {
    c.is_whitespace() || MARKS.contains(c)
}
pub fn literal_context(left: &str, right: &str) -> bool {
    left.matches('`').count() % 2 == 1
        || left.matches("```").count() % 2 == 1
        || literal(left.rsplit(boundary).next().unwrap())
        || literal(right.split(boundary).next().unwrap())
}
fn separate(left: &str, right: &str) -> bool {
    let Some(last) = left.chars().next_back() else {
        return false;
    };
    let Some(first) = right.chars().next() else {
        return false;
    };
    if han(last) {
        let word = right.split(boundary).next().unwrap();
        return terms().find(word).is_some_and(|m| {
            m.start() == 0
                && letters(m.as_str())
                && !compound(m.as_str(), word[m.end()..].chars().next())
                && !literal(word)
        });
    }
    if !han(first) {
        return false;
    }
    let Some(m) = rx!(r"[A-Za-z0-9.+#'’-]+$").find(left) else {
        return false;
    };
    let token = m.as_str();
    if version(token) {
        return !unit(first) && rx!(r"[a-zA-Z] +$").is_match(&left[..m.start()]);
    }
    letters(token) && !literal(token) && !compound(token, Some(first))
}
pub fn join(parts: &[String]) -> String {
    let mut out = String::new();
    for (i, part) in parts.iter().enumerate() {
        let next = parts.get(i + 1).and_then(|s| s.chars().next());
        if !compound(part, next)
            && (separate(&out, part)
                || out.ends_with(|c: char| c.is_ascii_alphabetic())
                    && part.starts_with(|c: char| c.is_ascii_alphabetic()))
        {
            out.push(' ')
        }
        out.push_str(part)
    }
    out
}
pub fn space(text: &str, before: &str, after: &str) -> String {
    format_names(text, before, after, &[])
}
pub(super) fn format_names(text: &str, before: &str, after: &str, protected: &[&str]) -> String {
    let (before, after) = (tail(before, 96), head(after, 48));
    if text.is_empty() || literal_context(before, after) {
        return text.into();
    }
    let mut out = String::with_capacity(text.len() + 8);
    if !compound(text, after.chars().next()) && separate(before, text) {
        out.push(' ')
    }
    let mut pos = 0;
    if letters(text) {
        let ranges: Vec<_> = protected
            .iter()
            .filter(|n| !n.is_empty())
            .flat_map(|n| text.match_indices(n).map(|(i, n)| i..i + n.len()))
            .collect();
        let free = |i| !ranges.iter().any(|r| r.start < i && i < r.end);
        for chunk in rx!(r"(?s)\x60{3}.*?(?:\x60{3}|$)|\x60[^\x60\n]*\x60?|<[^<>\n]*>|[^\s，。！？、：；“”‘’《》【】（）「」\x60<>]+").find_iter(text){
            if literal(chunk.as_str()){continue}
            for m in terms().find_iter(chunk.as_str()){
                let (start,end)=(chunk.start()+m.start(),chunk.start()+m.end());
                let left=text[..start].trim_end_matches(' ');
                let right=text[end..].trim_start_matches(' ');
                let (l,r)=(left.chars().next_back(),right.chars().next());
                if !(letters(m.as_str()) || version(m.as_str())&&l.is_some_and(|c|c.is_ascii_alphabetic())&&r.is_some_and(|c|han(c)&&!unit(c))){continue}
                let bound=compound(m.as_str(),r);
                let needs=|c|han(c)||MARKS.contains(c);
                if free(start)&&l.is_some_and(needs){
                    out.push_str(&text[pos..left.len()]);
                    if !bound&&l.is_some_and(han){out.push(' ')}
                    pos=start
                }
                if free(end)&&r.is_some_and(needs){
                    out.push_str(&text[pos..end]);
                    if !bound&&r.is_some_and(han){out.push(' ')}
                    pos=text.len()-right.len()
                }
            }
        }
    }
    out.push_str(&text[pos..]);
    if separate(text, after) {
        out.push(' ')
    }
    out
}
#[test]
fn boundaries() {
    for (s, expected) in [
        (
            "在Ubuntu 24.04上跑Qwen3-ASR。",
            "在 Ubuntu 24.04 上跑 Qwen3-ASR。",
        ),
        (
            "比较C++和C#，测试.NET项目。",
            "比较 C++ 和 C#，测试 .NET 项目。",
        ),
        ("我在example.com搜索", "我在example.com搜索"),
        ("去 B 站看 A 股。", "去B站看A股。"),
        ("收到  PDF   文件，  OK  。", "收到 PDF 文件，OK。"),
    ] {
        assert_eq!(space(s, "", ""), expected);
        assert_eq!(space(expected, "", ""), expected);
    }
    assert_eq!(space("Python", "我用", "写代码"), " Python ");
    assert_eq!(space("B", "去", "站"), "B");
}
