use crate::text::rx as re;
use crate::text::tail;
use similar::{Algorithm, DiffTag, capture_diff_slices, get_diff_ratio};
use std::{collections::HashSet, sync::LazyLock};

static TERMS: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r"[./\\~@#_-]*[A-Za-z][A-Za-z0-9_+#-]*(?:[./\\~:@%?&=]+[A-Za-z0-9_+#-]+)*")
        .unwrap()
});

fn terms(s: &str) -> HashSet<String> {
    let mut words: HashSet<_> = re!(r"[a-zA-Z0-9_+#-]{2,}")
        .find_iter(s)
        .map(|m| m.as_str().to_ascii_lowercase())
        .collect();
    for han in re!(r"\p{Han}{2,}").find_iter(s) {
        let run = han.as_str();
        for (a, b) in run.chars().zip(run.chars().skip(1)) {
            words.insert(format!("{a}{b}"));
        }
    }
    words
}

pub(super) fn select(s: &str, text: &str) -> String {
    let s = tail(s, 20_000).trim();
    let recent = tail(s, 1400);
    if recent.len() == s.len() {
        return recent.to_owned();
    }
    let mut room = 4096 - recent.chars().count();
    let query = terms(text);
    let mut choices = vec![];
    let mut offset = 0;
    for p in s[..s.len() - recent.len()].split_inclusive(['\n', '。', '！', '？']) {
        let mut rest = p;
        while !rest.is_empty() {
            let n = rest.char_indices().nth(420).map_or(rest.len(), |(i, _)| i);
            let passage = rest[..n].trim();
            rest = &rest[n..];
            let words = terms(passage);
            let hits = words.intersection(&query).count();
            if hits >= 2 || words.intersection(&query).any(|w| w.is_ascii()) {
                choices.push((hits as f32 / (words.len() as f32).sqrt(), offset, passage));
            }
            offset += 1;
        }
    }
    choices.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    let mut selected = vec![];
    for (_, i, p) in choices {
        let n = p.chars().count() + 1;
        if n <= room {
            selected.push((i, p));
            room -= n;
        }
    }
    selected.sort_unstable();
    selected
        .into_iter()
        .map(|(_, p)| p)
        .chain([recent])
        .collect::<Vec<_>>()
        .join("\n")
}

pub(super) fn protected(a: &str, b: &str) -> bool {
    let numbers = fancy!(
        r"(?:[+\-−＋－正负][ \t]*)?(?:\d+(?:[.:/]\d+)*[%％‰]?|[零〇一二三四五六七八九十百千万亿两]{2,}|(?<=[负正])一|[零〇二三四五六七八九两]|一(?=点|月|日|号|年|分|秒|时|小时|元|万|百|周|次|天|岁|公里))"
    );
    let nums = |s: &str| {
        numbers
            .find_iter(s)
            .map(|m| m.ok().map(|m| m.as_str().to_owned()))
            .collect::<Option<Vec<_>>>()
    };
    matches!((nums(a), nums(b)), (Some(x),Some(y)) if x == y) &&
        [&*TERMS,
         re!(r"不能|不要|不会|不|别|没|勿|未|无|禁止|拒绝|取消"),
         re!(r"我想|希望|我觉得|可能|也许|大概|估计|应该|尽量|必须|打算|建议|考虑|可以吗|能否|请问|最好|愿意"),
         re!(r"昨天|今天|明天|后天|上午|下午|晚上|早上|中午|凌晨|上周|下周|本周|周[一二三四五六日天]"),
         re!(r"[我你他她]们?(不|没有)?(允许|同意|授权|拒绝)|请|麻烦|谢谢|辛苦|拜托"),
         re!(r"开启|关闭|关掉|打开|同意|拒绝|发送|删除|保留|购买|出售|增加|减少|取消|接受|允许|上传|下载|启用|停用|禁用|收款|付款|(发给|寄给|转给|交给|抄送给?)\p{Han}{2,4}|[a-zA-Z0-9_.+-]*[/@\\][a-zA-Z0-9_/+@.\\-]+")
        ].iter().all(|re| re.find_iter(a).map(|m|m.as_str()).eq(re.find_iter(b).map(|m|m.as_str())))
}

fn content(text: &str) -> impl Iterator<Item = char> {
    text.chars().filter(|c| !"，。；、\n".contains(*c))
}

fn cues(s: &str) -> impl Iterator<Item = &str> {
    re!(r"您|能否|可否|能不能|可不可以|愿不愿意|要不要|恐怕|或许|好像|似乎|务必|千万|换行|另起一[行段]|[吗呢吧嘛呀啦哇哦呗哟啊！!]")
        .find_iter(s)
        .map(|m| m.as_str())
}

const STOPS: [char; 8] = ['。', '，', '！', '？', '；', ',', '!', '?'];

fn denial(s: &str) -> Option<&str> {
    re!(r"(?:不\p{Han}{0,3}|没|没有|别|勿)$")
        .find(s.trim_end())
        .map(|m| m.as_str())
}

fn prohibition(s: &str) -> Option<&str> {
    re!(r"^(?:不要|不能|禁止|不许|别|勿|(?:不是|不对|不行|不)$)")
        .find(s.trim())
        .map(|m| m.as_str())
}

fn reversals(s: &str) -> impl Iterator<Item = (Option<&str>, Option<&str>)> {
    s.split(STOPS)
        .map(|part| (prohibition(part), denial(part)))
        .filter(|p| p.0.is_some() || p.1.is_some())
}

fn accepted(source: &str, output: &str, history: &str) -> bool {
    if source == output {
        return true;
    }
    if output.is_empty()
        || !protected(source, output)
        || !cues(source).eq(cues(output))
        || !reversals(source).eq(reversals(output))
        || source.matches(['？', '?']).count() > output.matches(['？', '?']).count()
        || source.ends_with(['？', '?']) && !output.ends_with(['？', '?'])
    {
        return false;
    }
    let a: Vec<char> = source.chars().collect();
    let b: Vec<char> = output.chars().collect();
    if b.len() * 100 < 55 * a.len() || b.len() * 100 > 132 * a.len() + 300 {
        return false;
    }
    if a.len() <= 96 {
        let transitions = re!(r"(^|[。！？\n])(还有|另外|不过|最后|同时)，");
        if transitions.find_iter(source).count() > transitions.find_iter(output).count()
            || b.len() > a.len() && source.replace('了', "") == output.replace('了', "")
        {
            return false;
        }
    }
    if content(source).eq(content(output)) {
        return true;
    }
    if !history.is_empty() {
        let previous = terms(history);
        if terms(output)
            .difference(&terms(source))
            .any(|word| previous.contains(word))
        {
            return false;
        }
    }
    let diff = capture_diff_slices(Algorithm::Myers, &a, &b);
    if get_diff_ratio(&diff, a.len(), b.len()) < if a.len() <= 24 { 0.84 } else { 0.64 } {
        return false;
    }
    let mut aligned = vec![false; a.len()];
    for op in diff {
        let (tag, x, y) = op.as_tag_tuple();
        if tag == DiffTag::Equal {
            aligned[x].fill(true);
        } else if x.len().max(y.len()) > 24
            || y.is_empty() && x.len() > 7
            || (x.start == 0 || x.end == a.len()) && x.len() > 6
        {
            return false;
        }
    }
    let (mut n, mut kept) = (0, 0);
    for (ch, shared) in a.iter().copied().zip(aligned).chain([('。', false)]) {
        if "，,。！？!?；;\n".contains(ch) {
            if n >= 3 && kept * 100 < n * 35 {
                return false;
            }
            n = 0;
            kept = 0;
        } else if ch.is_alphanumeric() {
            n += 1;
            kept += i32::from(shared);
        }
    }
    true
}

// When a rewrite fails, borrow only pauses inside runs with two matching characters on each side.
fn pauses(source: &str, output: &str) -> Option<String> {
    if source.matches('。').nth(2).is_none() || output.len() > source.len() * 2 {
        return None;
    }
    let index = |s: &str| {
        s.char_indices()
            .filter(|(_, c)| !matches!(c, '。' | '，'))
            .unzip::<_, _, Vec<_>, Vec<_>>()
    };
    let (old, a) = index(source);
    let (new, b) = index(output);
    let diff = capture_diff_slices(Algorithm::Myers, &a, &b);
    if get_diff_ratio(&diff, a.len(), b.len()) < 0.8 {
        return None;
    }
    let (mut start, mut count) = (0, 0);
    let mut out = String::with_capacity(source.len());
    for op in diff {
        let (tag, x, y) = op.as_tag_tuple();
        if tag != DiffTag::Equal || x.len() < 4 {
            continue;
        }
        for i in x.start + 2..x.end - 1 {
            let j = y.start + (i - x.start);
            let left = old[i - 1] + a[i - 1].len_utf8();
            let proposed = &output[new[j - 1] + b[j - 1].len_utf8()..new[j]];
            if &source[left..old[i]] == "。"
                && matches!(proposed, "" | "，")
                && a[i - 1..=i].iter().all(|c| matches!(c, '㐀'..='鿿'))
            {
                if proposed.is_empty()
                    && (denial(&source[..left]).is_some()
                        || source[old[i]..]
                            .split(STOPS)
                            .next()
                            .and_then(prohibition)
                            .is_some())
                {
                    continue;
                }
                out.push_str(&source[start..left]);
                out.push_str(proposed);
                start = old[i];
                count += 1;
            }
        }
    }
    out.push_str(&source[start..]);
    (count >= 2).then_some(out)
}

fn restore<'a>(
    source: &'a str,
    output: &'a str,
    pattern: &regex::Regex,
    phrases: bool,
) -> std::borrow::Cow<'a, str> {
    let frame = |s: &str| {
        pattern
            .replace_all(s, "\u{fffc}")
            .chars()
            .filter(|c| !c.is_whitespace() && !"，。；、！？".contains(*c))
            .collect::<String>()
    };
    let aligned = std::cell::LazyCell::new(|| frame(source) == frame(output));
    let mut original = pattern.find_iter(source);
    pattern.replace_all(output, |cap: &regex::Captures| {
        let word = &output[cap.get(0).unwrap().range()];
        let Some(old) = original.next().map(|m| m.as_str()) else {
            return word;
        };
        if phrases && !(old.contains(' ') || word.contains(' ')) {
            return word;
        }
        let letters = |s: &str| s.replace(' ', "");
        if old.eq_ignore_ascii_case(word)
            || phrases && letters(old).eq_ignore_ascii_case(&letters(word))
            || *aligned
        {
            old
        } else {
            word
        }
    })
}

pub(super) fn validate(source: &str, proposed: &str, history: &str) -> String {
    if source == proposed {
        return source.to_owned();
    }
    if re!(r"<\||\x1b|整理后|原文：|好的，以下|本次口述(内容)?(如下)?：|前文：").is_match(proposed)
    {
        return source.to_owned();
    }
    let phrases = re!(r"[A-Za-z]+(?: +[A-Za-z]+)*");
    let proposed = restore(source, proposed, phrases, true);
    let adjusted = restore(source, &proposed, &TERMS, false);
    if accepted(source, &adjusted, history) {
        return adjusted.into_owned();
    }
    if source.chars().count() >= 65 {
        let ends = ['。', '！', '？'];
        let old = source.split_inclusive(ends);
        let new = adjusted.split_inclusive(ends);
        if old.clone().count() == new.clone().count() {
            let saved: String = old
                .zip(new)
                .map(|(a, b)| if accepted(a, b, history) { b } else { a })
                .collect();
            if saved != source && accepted(source, &saved, history) {
                return saved;
            }
        }
    }
    pauses(source, &adjusted)
        .filter(|s| accepted(source, s, history))
        .unwrap_or_else(|| source.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserve_names_while_recovering_safe_punctuation() {
        let s = "先看。GitHub 的更新。再用 GitLab。";
        assert_eq!(
            validate(s, "先看 GitLab 的更新，再用 github。", ""),
            "先看 GitHub 的更新，再用 GitLab。"
        );
        for proposal in [
            "先看新版 GitLab 的更新，再用 GitLab。",
            "先看 GitHub 的更新。",
            "不要看 github 的更新，再用 GitLab。",
        ] {
            assert_eq!(validate(s, proposal, ""), s);
        }
    }

    #[test]
    fn keep_word_boundaries_when_restoring_punctuation() {
        let source = "我想。使用 GitHub 查看 Open Source 项目。";
        assert_eq!(
            validate(source, "我想使用 Git Hub 查看 opensource 项目。", ""),
            "我想使用 GitHub 查看 Open Source 项目。"
        );
        for bad in [
            "我想使用 Git Hub 查看项目。",
            "我不想使用 Git Hub 查看 opensource 项目。",
        ] {
            assert_eq!(validate(source, bad, ""), source);
        }
    }

    #[test]
    fn keep_english_spans_when_the_editor_both_splits_and_misspells() {
        let heard = "请用 GitHub。查看 Open Source 项目。再试下 Rust。";
        let edit = "请用 Git Hab 查看 opensauce 项目，再试下 rust。";
        let kept = "请用 GitHub 查看 Open Source 项目，再试下 Rust。";
        assert_eq!(validate(heard, edit, ""), kept);
        for bad in [
            "请用 Git Hab 删除 opensauce 项目，再试下 rust。",
            "请用 Git Hab 查看项目，再试下 rust。",
            "请用 Git Hab 查看 opensauce 项目，不再试下 rust。",
        ] {
            assert_eq!(validate(heard, bad, ""), heard);
        }
    }

    #[test]
    fn punctuation_can_rejoin_words_seen_in_context() {
        let heard = "我在。整理。书架。上的。画册。";
        let edited = "我在整理书架上的画册。";
        assert_eq!(validate(heard, edited, "我正在整理书房。"), edited);
        assert_eq!(
            validate("编号是 1。2。", "编号是 12。", ""),
            "编号是 1。2。"
        );
    }

    #[test]
    fn rejects_changes_of_meaning() {
        for (a, b) in [
            ("明天", "今天"),
            ("下午", "上午"),
            ("李华", "姜敏"),
            ("−20", "20"),
            ("不要", "请"),
            ("建议", "同意"),
            ("--soft", "soft"),
            ("？", "。"),
        ] {
            let original =
                "明天下午建议把读数设为 −20，不要运行 git reset --soft，发给李华，可以吗？";
            assert_eq!(
                validate(original, &original.replace(a, b), "姜敏已经离职。"),
                original
            );
        }
        assert!(accepted(
            "请用 Python，读数为-20度。",
            "请用 Python。读数为-20度。",
            ""
        ));
        assert!(!accepted("另外，明天再约。", "另外明天再约。", ""));
        assert!(!accepted("我明天要去开会。", "我明天要去开会了。", ""));
        assert!(!accepted("请注意，明天要带电脑。", "明天要带电脑。", ""));
    }

    #[test]
    fn retrieves_relevant_earlier_context() {
        let history = format!(
            "海星项目采用 GTK。{}{}",
            "天气很好。".repeat(75),
            "开会讨论。".repeat(350)
        );
        let selected = select(&history, "海星项目的界面如何？");
        assert!(selected.starts_with("海星项目采用 GTK。"));
        assert!(!selected.contains("天气很好"));
        assert!(selected.ends_with(tail(&history, 1400)) && selected.chars().count() <= 4096);
    }
}
