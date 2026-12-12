use super::{RATE, decode::decode, guard, punctuation};
use crate::text::rx as re;
use crate::{
    keyboard::TECH,
    text::{head, tail},
};
use regex::Regex;
use sherpa_onnx::OfflineRecognizer;
use similar::{Algorithm, DiffTag, capture_diff_slices, get_diff_ratio};

const NUM: &str = "零〇一二三四五六七八九十百千万亿两幺";
const DOUBLE: &str = "爸妈爷奶姥叔姑姨哥姐弟妹宝娃家人各个次年月日常刚明白清楚确实真切仔细安静轻快慢渐远近高兴开心干净大小谢拜哈嘿呵嘻嗯啊好行等稍悄处看听想说讲试问读写走忙玩聊改笑转谈";

pub(super) fn strip(raw: &str) -> String {
    let cleaned = re!(r"<\|[^<>]*?(\|>|$)|(?i:[<\[](sil|noise|blank|unk|pad|s|/s)[>\]])")
        .replace_all(raw, "");
    let text = fancy!(r"(?<![A-Za-z0-9_])SIL(?![A-Za-z0-9_-])").replace_all(&cleaned, "");
    if text.chars().any(char::is_alphanumeric) {
        text.trim().to_owned()
    } else {
        String::new()
    }
}

pub(super) fn preview(text: &str, tokens: &[String], times: &[f32]) -> (String, bool) {
    let mut result = String::new();
    let mut echoes = 0;
    if tokens.len() == times.len() && strip(&tokens.concat()) == text {
        let han = |w: &str| re!(r"^\p{Han}$").is_match(w) && !NUM.contains(w);
        let mut i = 0;
        while i < tokens.len() {
            let word = &tokens[i];
            if i > 0
                && han(word)
                && word == &tokens[i - 1]
                && (0.0..=0.165).contains(&(times[i] - times[i - 1]))
            {
                let burst = i >= 2 && word == &tokens[i - 2];
                echoes += if burst { 2 } else { 1 };
                if burst || !DOUBLE.contains(word) {
                    i += 1;
                    continue;
                }
            } else if i >= 2
                && i + 1 < tokens.len()
                && han(word)
                && han(&tokens[i + 1])
                && tokens[i - 2..i] == tokens[i..i + 2]
            {
                let dt = (times[i] - times[i - 2]).max(times[i + 1] - times[i - 1]);
                if dt <= 0.33 {
                    echoes += 1;
                }
                if dt <= 0.165 {
                    i += 2;
                    continue;
                }
            }
            result.push_str(word);
            i += 1;
        }
    } else {
        result.push_str(text);
    }
    let result = strip(&result)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    (
        fancy!(r"(?<=\p{Han}) +(?=\p{Han})")
            .replace_all(&result, "")
            .into_owned(),
        echoes >= 2,
    )
}

fn english() -> &'static Regex {
    re!(r"[A-Za-z][A-Za-z0-9_+#-]*")
}
fn known(term: &str) -> Option<&'static str> {
    TECH.split_whitespace()
        .find(|w| w.eq_ignore_ascii_case(term))
}
fn unknown(s: &str) -> bool {
    english()
        .find_iter(s)
        .any(|m| m.len() > 1 && known(m.as_str()).is_none())
}
fn literal(text: &str, m: regex::Match<'_>) -> bool {
    re!(r"[a-zA-Z0-9_./\\@#$=:+\-\x60]$|(变量|函数|文件名|标识符|用户名|账号|名字|名叫|名为|应用名) *$").is_match(&text[..m.start()])
        || re!(r"^([/\\@=(\x60]|\.[A-Za-z0-9_])").is_match(&text[m.end()..])
}

fn skeleton(s: &str) -> String {
    english()
        .replace_all(s, "#")
        .chars()
        .filter(|c| c.is_alphanumeric() || *c == '#')
        .collect()
}

fn restored(a: &str, b: &str) -> Option<&'static str> {
    if a.len() < 3
        || a.len() >= b.len()
        || b.len() - a.len() > 2
        || !b.starts_with(a) && !b.ends_with(a)
    {
        return None;
    }
    known(b)
}

fn corroborate(text: &str, m: regex::Match<'_>, b: &str, local: &str) -> Option<&'static str> {
    let left = skeleton(&text[..m.start()]);
    let right = skeleton(&text[m.end()..]);
    let (l, r) = (tail(&left, 2), head(&right, 2));
    if l.chars().count() != 2
        || r.chars().count() != 2
        || skeleton(text).matches(&format!("{l}#{r}")).count() != 1
    {
        return None;
    }
    let a = m.as_str().to_ascii_lowercase();
    let witness = english().find_iter(local).find(|x| {
        skeleton(&local[..x.start()]).ends_with(l)
            && skeleton(&local[x.end()..]).starts_with(r)
            && !literal(local, *x)
    })?;
    let c = witness.as_str().to_ascii_lowercase();
    if [a.as_str(), b, c.as_str()]
        .iter()
        .any(|w| w.len() > 17 || !w.bytes().all(|v| v.is_ascii_alphabetic()))
    {
        return None;
    }
    let drops = |s: &str, target: &str| {
        s.len() == target.len() + 1
            && (1..s.len() - 1).any(|i| s[..i] == target[..i] && s[i + 1..] == target[i..])
    };
    let mut options = TECH.split_whitespace().filter(|term| {
        let term = term.to_ascii_lowercase();
        if a == b {
            c == term
                && (2..=3).any(|n| {
                    n < term.len()
                        && (1..term.len() - n)
                            .any(|i| a == format!("{}{}", &term[..i + n], &term[i..]))
                })
        } else if a.len() <= 4 && b.len() >= 5 && b.ends_with(&a) && c.ends_with(&a) && b != c {
            term.ends_with(&a) && (term == b || drops(&term, b)) && (term == c || drops(&c, &term))
        } else {
            a.len() >= 4
                && b.len() >= 4
                && (drops(&a, b) || drops(b, &a))
                && (term == c || drops(&c, &term))
                && term.starts_with(&a[..1])
                && term.ends_with(&a[a.len() - 2..])
        }
    });
    let word = options.next()?;
    options.next().is_none().then_some(word)
}

fn vocabulary(text: &str, other: &str, local: &str) -> String {
    let mut text = text.to_owned();
    if let (Some(a), Some(b)) = (
        re!(r"(?i)g[ei]t *(hub|upub)").find(&text),
        re!(r"(?i)gitt? *hub").find(other),
    ) && re!(r"^\s*(上(的)?|的)?(项目|仓库|代码|分支|主页|开源|链接|账号|地址)")
        .is_match(&text[a.end()..])
        && !literal(&text, a)
        && !literal(other, b)
        && text[..a.start()] == other[..b.start()]
        && text[a.end()..] == other[b.end()..]
    {
        text.replace_range(a.range(), "GitHub");
    }
    let mut words = english().find_iter(other);
    let aligned = !other.is_empty() && skeleton(&text) == skeleton(other);
    let result = english().replace_all(&text, |cap: &regex::Captures| {
        let m = cap.get(0).unwrap();
        let next = words.next();
        let word = m.as_str();
        if literal(&text, m) {
            return word.to_owned();
        }
        if let Some(name) = known(word) {
            return name.to_owned();
        }
        if aligned
            && let Some(n) = next
            && !literal(other, n)
        {
            let b = n.as_str().to_ascii_lowercase();
            if let Some(name) = restored(&word.to_ascii_lowercase(), &b)
                .or_else(|| corroborate(&text, m, &b, local))
            {
                return name.to_owned();
            }
        }
        word.to_owned()
    });
    let result = re!(r"乌[班邦本布斑]图|乌班兔").replace_all(&result, "Ubuntu");
    re!(r"(青年|[轻清青][岩颜盐]|[清青]言)的?输入法")
        .replace_all(&result, "轻言输入法")
        .into_owned()
}

pub(super) fn correct(model: &OfflineRecognizer, samples: &[f32]) -> Option<(String, String)> {
    let first = decode(model, samples, Some(RATE))?;
    let raw = first.text;
    if raw.is_empty() {
        return None;
    }
    let times = first.timestamps.as_deref().unwrap_or(&[]);
    let mut draft = punctuation::pauses(&raw, &first.tokens, times);
    let ambiguous = re!(r"(^|[，。！？；])(千万|一定|可|请|也|先)被\p{Han}{3}").is_match(&raw);
    if unknown(&raw) || ambiguous {
        let alternate = |audio: &[f32]| {
            decode(model, audio, Some(RATE * 16 / 100))
                .map(|r| r.text)
                .unwrap_or_default()
        };
        let second = alternate(samples);
        let mut local = String::new();
        if first.tokens.len() == times.len() && first.tokens.concat() == raw {
            if ambiguous && !raw.contains('了') && raw.replacen('被', "别", 1) == second {
                let tail = 2 * RATE / 5;
                let mean = |s: &[f32]| s.iter().map(|f| f.abs()).sum::<f32>() / s.len() as f32;
                if samples.len() > tail
                    && times
                        .last()
                        .is_some_and(|t| samples.len() as f32 / RATE as f32 - (t - 1.) >= 0.8)
                    && 2. * mean(&samples[samples.len() - tail..]) < mean(samples)
                    && alternate(&samples[..samples.len() - tail]) == second
                {
                    draft = second.clone();
                }
            }
            if skeleton(&raw) == skeleton(&second) {
                for (a, b) in english().find_iter(&raw).zip(english().find_iter(&second)) {
                    if literal(&raw, a)
                        || known(a.as_str()).is_some()
                        || restored(
                            &a.as_str().to_ascii_lowercase(),
                            &b.as_str().to_ascii_lowercase(),
                        )
                        .is_some()
                    {
                        continue;
                    }
                    if a.len() < 2 || b.len() < 4 || a.len() > 16 || b.len() > 16 {
                        continue;
                    }
                    let mut offset = 0;
                    if let Some(i) = first.tokens.iter().position(|w| {
                        offset += w.len();
                        offset > a.start()
                    }) {
                        let center = ((times[i] - 1.) * RATE as f32) as usize;
                        if center <= samples.len() {
                            local = alternate(
                                &samples[center.saturating_sub(2 * RATE)
                                    ..(center + 2 * RATE).min(samples.len())],
                            );
                            break;
                        }
                    }
                }
            }
        }
        draft = vocabulary(&draft, &second, &local);
    } else {
        draft = vocabulary(&draft, "", "");
    }
    Some((raw, draft))
}

fn compact(s: &str) -> Vec<char> {
    s.to_ascii_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect()
}

pub(super) fn needs_review(fast: &str, live: &str) -> bool {
    let (a, b) = (compact(fast), compact(live));
    let special = re!(r"不|没|别|\d+");
    !a.is_empty()
        && (unknown(fast)
            || special
                .find_iter(fast)
                .map(|m| m.as_str())
                .ne(special.find_iter(live).map(|m| m.as_str()))
            || a != b
                && get_diff_ratio(
                    &capture_diff_slices(Algorithm::Myers, &a, &b),
                    a.len(),
                    b.len(),
                ) < 0.91)
}

fn clock(s: &str) -> String {
    re!(r"(早上|上午|中午|下午|晚上|凌晨|今晚|明早)([零一二两三四五六七八九十]{1,3})点")
        .replace_all(s, |c: &regex::Captures| {
            let hour = c[2].replace('两', "二");
            let digit = |v: &str| {
                "零一二三四五六七八九"
                    .chars()
                    .position(|d| v.starts_with(d))
            };
            let n = match hour.split_once('十') {
                Some((h, t)) => digit(h).unwrap_or(1) * 10 + digit(t).unwrap_or(0),
                None => digit(&hour).unwrap_or(99),
            };
            if n <= 24 {
                format!("{}{n}点", &c[1])
            } else {
                c[0].to_owned()
            }
        })
        .into_owned()
}

fn simplified(text: &str) -> Option<String> {
    use std::ffi::{CStr, CString, c_char, c_void};
    #[link(name = "libopencc.so.1.1", kind = "dylib", modifiers = "+verbatim")]
    unsafe extern "C" {
        fn opencc_open(path: *const c_char) -> *mut c_void;
        fn opencc_close(handle: *mut c_void) -> i32;
        fn opencc_convert_utf8(
            handle: *mut c_void,
            input: *const c_char,
            size: usize,
        ) -> *mut c_char;
        fn opencc_convert_utf8_free(output: *mut c_char);
    }
    let original = CString::new(text).ok()?;
    unsafe {
        let handle = opencc_open(c"/usr/share/opencc/t2s.json".as_ptr());
        if handle.is_null() || handle as isize == -1 {
            return None;
        }
        let output = opencc_convert_utf8(handle, original.as_ptr(), text.len());
        opencc_close(handle);
        if output.is_null() {
            return None;
        }
        let value = CStr::from_ptr(output).to_str().ok().map(str::to_owned);
        opencc_convert_utf8_free(output);
        value
    }
}

pub(super) fn choose(fast: &str, live: &str, second: &str) -> Option<String> {
    let second = clock(simplified(second).as_deref().unwrap_or(second));
    if !guard::protected(fast, &second)
        || second.contains('\n')
        || fancy!(r"(.{2,12})\1{3,}").is_match(&second).unwrap_or(true)
    {
        return None;
    }
    let (a, b) = (compact(fast), compact(&second));
    if b.is_empty() || b.len() * 100 < 65 * a.len() || b.len() * 10 > a.len() * 14 + 20 {
        return None;
    }
    let changes = capture_diff_slices(Algorithm::Myers, &a, &b);
    if get_diff_ratio(&changes, a.len(), b.len()) < 0.78 {
        return None;
    }
    let witness = compact(live);
    for change in changes {
        let (tag, x, y) = change.as_tag_tuple();
        if tag == DiffTag::Equal {
            continue;
        }
        if x.len().max(y.len()) > 7 {
            return None;
        }
        let phrase = &a[x.start.saturating_sub(2)..(x.end + 2).min(a.len())];
        if phrase.len() >= 3
            && witness.windows(phrase.len()).any(|w| w == phrase)
            && !b.windows(phrase.len()).any(|w| w == phrase)
        {
            return None;
        }
    }
    Some(second)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn echoes_and_numbers() {
        for (raw, shown) in [
            ("打打开门门门", "打开门"),
            ("打开打开打开", "打开"),
            ("看看妈妈", "看看妈妈"),
            ("一一对应，电话10000。", "一一对应，电话10000。"),
        ] {
            let tokens: Vec<_> = raw.chars().map(|c| c.to_string()).collect();
            let times: Vec<_> = (0..tokens.len()).map(|n| n as f32 * 0.04).collect();
            assert_eq!(preview(raw, &tokens, &times).0, shown);
        }
    }

    #[test]
    fn keep_paths_and_require_acoustic_agreement() {
        assert_eq!(vocabulary("打开轻颜输入法。", "", ""), "打开轻言输入法。");
        assert_eq!(
            vocabulary("使用thon开发。", "使用python开发。", ""),
            "使用Python开发。"
        );
        assert_eq!(
            vocabulary("使用thon开发。", "学python编程。", ""),
            "使用thon开发。"
        );
        assert_eq!(
            vocabulary("路径/opt/linux/bin", "", ""),
            "路径/opt/linux/bin"
        );
        assert_eq!(
            vocabulary(
                "改用payon编译。",
                "改用paon编译。",
                "想改用paython编译这个库。"
            ),
            "改用Python编译。"
        );
        assert_eq!(
            vocabulary("尝试ws系统。", "尝试Windws系统。", "尝试Windoaws系统。"),
            "尝试Windows系统。"
        );
        assert_eq!(
            vocabulary("更新get upub的分支。", "更新gitthub的分支。", ""),
            "更新GitHub的分支。"
        );
    }

    #[test]
    fn second_opinion() {
        let fast = "开放时间早上9点至下午5点。";
        let live = "开放时间早上九点至于下下午五点";
        assert!(choose(fast, live, &fast.replace('放', "饭")).is_none());
        assert!(choose(fast, live, &fast.replace('9', "8")).is_none());
        assert_eq!(
            choose(fast, live, &live.replace("至于下", "至")).unwrap(),
            fast.trim_end_matches('。')
        );
    }
}
