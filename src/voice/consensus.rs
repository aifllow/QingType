use crate::text::{head, lexicon, tail, terms};
use regex::Match;
use std::{collections::BTreeMap, ops::Range};

fn context(text: &str, span: Range<usize>) -> (&str, &str) {
    let gap = |c: char| !c.is_alphanumeric();
    (
        tail(text[..span.start].trim_end_matches(gap), 2),
        head(text[span.end..].trim_start_matches(gap), 2),
    )
}

fn aligned((left, right): (&str, &str), (before, after): (&str, &str)) -> bool {
    if [(left, before), (right, after)]
        .iter()
        .any(|(a, b)| !a.is_empty() && !b.is_empty() && !a.eq_ignore_ascii_case(b))
    {
        return false;
    }
    left.chars().count() == 2 && left.eq_ignore_ascii_case(before)
        || right.chars().count() == 2 && right.eq_ignore_ascii_case(after)
        || [left, right, before, after].iter().all(|s| s.is_empty())
}

fn expanded(word: &str, candidate: &str) -> bool {
    let mut letters = candidate.bytes();
    candidate.len() > word.len()
        && candidate.len() <= 3 * word.len()
        && word.as_bytes()[0] == candidate.as_bytes()[0]
        && word.bytes().all(|b| letters.any(|c| c == b))
}

// CTC decoding sometimes drops one interior wordpiece or repeats its ending.
fn wordpiece(raw: &str, full: &str) -> bool {
    if raw.len() < 5 || full.len() < 6 {
        return false;
    }
    if let Some(extra) = raw.strip_prefix(full) {
        return (2..full.len()).contains(&extra.len())
            && (full.ends_with(extra) || extra.len() >= 3 && full[1..].contains(extra));
    }
    let Some(gap @ 1..=4) = full.len().checked_sub(raw.len()) else {
        return false;
    };
    (raw.len() >= 6 || gap == 1)
        && (2..=raw.len() - 2).any(|i| raw[..i] == full[..i] && raw[i..] == full[i + gap..])
}

// Two clipped readings can jointly cover a word. Use only a prefix and
// suffix actually heard at this position, never a nearest dictionary match.
fn combine<'a>(dict: &'a lexicon::Lexicon, a: &str, b: &str) -> Option<&'a str> {
    if !(5..=20).contains(&a.len())
        || !(5..=20).contains(&b.len())
        || a.len().abs_diff(b.len()) > 3
        || a.starts_with(b)
        || b.starts_with(a)
        || dict.canonical(b).is_some()
        || terms::established(b)
        || terms::ENGLISH.acronyms.contains(b)
    {
        return None;
    }
    let mut best = None;
    let mut full = String::with_capacity(a.len().min(b.len()) + 4);
    for (left, right) in [(a, b), (b, a)] {
        for len in a.len().max(b.len()) + 1..=a.len().min(b.len()) + 4 {
            for i in 2.max(len - right.len())..=left.len().min(len - 2) {
                full.clear();
                full.push_str(&left[..i]);
                full.push_str(&right[right.len() - (len - i)..]);
                if let Some((word, 100..)) = dict.lookup(&full)
                    && word == full
                    && [a, b]
                        .iter()
                        .all(|s| word.starts_with(*s) || wordpiece(s, word))
                {
                    if best.is_some_and(|prior| prior != word) {
                        return None;
                    }
                    best = Some(word);
                }
            }
        }
    }
    best
}

fn tokens<'a>(s: &'a str, reserved: &[&str]) -> Vec<Match<'a>> {
    terms::english()
        .find_iter(s)
        .take(64)
        .filter(|m| {
            (2..=32).contains(&m.len())
                && m.as_str().bytes().all(|b| b.is_ascii_alphabetic())
                && !terms::custom(m.as_str(), reserved)
                && !terms::literal(s, *m)
        })
        .collect()
}

fn fragments<'a>(
    dict: &'a lexicon::Lexicon,
    text: &str,
    token: Match<'_>,
    other: &str,
    reserved: &[&str],
) -> Option<&'a str> {
    let raw = token.as_str();
    if !(3..=5).contains(&raw.len())
        || !raw.bytes().any(|b| b.is_ascii_uppercase())
        || !raw.bytes().any(|b| b.is_ascii_lowercase())
        || !text.chars().any(|c| matches!(c, '㐀'..='鿿'))
    {
        return None;
    }
    let key = raw.to_ascii_lowercase();
    let (l, r) = context(text, token.range());
    if l.chars().count() != 2 || r.chars().count() != 2 {
        return None;
    }
    let anchor = |s: &str, end| head(s[end..].trim_start().trim_start_matches('的'), 2).to_owned();
    let suffix = anchor(text, token.end());
    let mut matches = tokens(other, reserved).into_iter().filter(|v| {
        let (left, _) = context(other, v.range());
        left == l && anchor(other, v.end()) == suffix
    });
    let second = matches.next()?.as_str().to_ascii_lowercase();
    if matches.next().is_some()
        || second == key
        || second.len() < 3
        || dict.canonical(&second).is_some()
        || terms::established(&second)
        || terms::ENGLISH.acronyms.contains(&second)
    {
        return None;
    }
    let mut sounds = terms::sound(&key);
    sounds.extend(terms::sound(&second));
    let mut names = dict.vocabulary().filter(|s| {
        if !terms::brand(s) || terms::custom(s, reserved) {
            return false;
        }
        let name = s.to_ascii_lowercase();
        [key.as_str(), second.as_str()]
            .iter()
            .all(|w| name.ends_with(&w[w.len() - 1..]) && expanded(w, &name))
            && terms::sound(&name).iter().all(|b| sounds.contains(b))
    });
    let name = names.next()?;
    names.next().is_none().then_some(name)
}

fn nearby_names<'a>(nearby: &[&'a str], reserved: &[&str]) -> Vec<&'a str> {
    nearby
        .iter()
        .filter(|s| !crate::text::sensitive(s))
        .flat_map(|s| tokens(s, reserved))
        .map(|m| m.as_str())
        .filter(|w| w.len() >= 5 && terms::brand(w))
        .take(32)
        .collect()
}

pub(super) fn restore(text: &mut String, readings: [&str; 3], reserved: &[&str], nearby: &[&str]) {
    if !text.bytes().any(|c| c.is_ascii_alphabetic())
        || readings.iter().all(|s| s.is_empty())
        || crate::text::sensitive(text)
    {
        return;
    }
    let dict = lexicon::current();
    let tracks = readings.map(|s| tokens(s, reserved));
    let names = nearby_names(nearby, reserved);
    let mut edits = vec![];
    let original = tokens(text, reserved);
    for (position, &m) in original.iter().enumerate() {
        let raw = m.as_str();
        let key = raw.to_ascii_lowercase();
        let caps = raw.bytes().all(|b| b.is_ascii_uppercase());
        if key.len() < 3
            || dict.canonical(&key).is_some()
            || dict.lookup(&key).is_some()
            || terms::established(&key)
            || terms::ENGLISH.acronyms.contains(&key)
        {
            continue;
        }
        let here = context(text, m.range());
        // A repeated anchor is ambiguous in isolation. Require the entire
        // sentence scaffold, token position and a long, independently heard
        // streaming stem before accepting such a match.
        if !caps
            && raw[1..] == key[1..]
            && key.len() >= 6
            && original.len() == tracks[0].len()
            && let Some(candidate) = tracks[0].get(position)
            && let Some(stem) = tracks[2].get(position)
            && stem.len() >= 6
            && aligned(here, context(readings[2], stem.range()))
        {
            let full = candidate.as_str().to_ascii_lowercase();
            let heard = stem.as_str().to_ascii_lowercase();
            if full.len() >= 8
                && full.starts_with(&key[..3])
                && expanded(&key, &full)
                && full.starts_with(&heard[..heard.len() - 1])
                && !heard.eq_ignore_ascii_case(raw)
                && dict
                    .lookup(&full)
                    .is_some_and(|(name, n)| name == full && n >= 140)
                && !original
                    .iter()
                    .any(|w| w.as_str().eq_ignore_ascii_case(&full))
                && terms::english().replace_all(text, "#")
                    == terms::english().replace_all(readings[0], "#")
            {
                edits.push((m.range(), candidate.as_str().to_owned()));
                continue;
            }
        }
        if [here.0, here.1]
            .iter()
            .all(|s| s.is_empty() || text.matches(*s).nth(1).is_some())
            && here != ("", "")
        {
            continue;
        }
        let confirmed = tracks.iter().enumerate().any(|(i, line)| {
            line.iter().any(|v| {
                v.as_str().eq_ignore_ascii_case(raw)
                    && aligned(here, context(readings[i], v.range()))
            })
        });
        if !caps && raw[1..] != key[1..] {
            if !confirmed
                && let Some(name) = fragments(&dict, text, m, readings[0], reserved)
                && !original
                    .iter()
                    .any(|w| w.as_str().eq_ignore_ascii_case(name))
            {
                edits.push((m.range(), name.to_owned()));
            }
            continue;
        }
        let mut choices = BTreeMap::<String, (usize, bool)>::new();
        let mut offer = |word: String, track: usize, clear: bool| {
            let (source, accepted) = choices.entry(word).or_insert((track, false));
            *accepted |= clear || *source != track;
        };
        for (idx, line) in tracks.iter().enumerate() {
            let other = readings[idx];
            for (j, &v) in line.iter().enumerate() {
                if !v.as_str()[..1].eq_ignore_ascii_case(&key[..1])
                    || v.as_str().eq_ignore_ascii_case(raw)
                {
                    continue;
                }
                let first = v.as_str().to_ascii_lowercase();
                let anchored = here == context(other, v.range())
                    && here.0.chars().count() == 2
                    && here.1.chars().count() == 2;
                // The document may confirm the casing of a rare name, but the
                // full spelling must also occur in an aligned acoustic reading.
                if !caps
                    && !confirmed
                    && key.len() >= 4
                    && aligned(here, context(other, v.range()))
                    && (terms::one_edit(&key, &first) || wordpiece(&key, &first))
                {
                    for &name in &names {
                        if name.eq_ignore_ascii_case(&first)
                            && dict.canonical(&first).is_none_or(|proper| proper == name)
                        {
                            offer(name.into(), idx, true);
                        }
                    }
                }
                let Some((name, n)) = dict.lookup(&first) else {
                    if anchored
                        && !caps
                        && let Some(full) = combine(&dict, &key, &first)
                        && !terms::custom(full, reserved)
                    {
                        offer(full.into(), idx, true);
                    }
                    continue;
                };
                if !caps
                    && n >= 100
                    && key.starts_with(&first)
                    && let Some(&next) = line.get(j + 1)
                    && &other[v.end()..next.start()] == " "
                    && key[first.len()..].eq_ignore_ascii_case(next.as_str())
                    && !next.as_str().eq_ignore_ascii_case(name)
                    && let Some((second, 100..)) = dict.lookup(&key[first.len()..])
                    && aligned(here, context(other, v.start()..next.end()))
                {
                    offer(format!("{name} {second}"), idx, !confirmed);
                }
                if name.len() < 3
                    || (caps && !name.bytes().all(|b| b.is_ascii_uppercase()))
                    || (!caps && terms::ENGLISH.names.contains(&first))
                    || !aligned(here, context(other, v.range()))
                {
                    continue;
                }
                let close = terms::one_edit(&key, &first);
                let strong = close
                    && !caps
                    && key.len() >= 4
                    && first.len() >= 5
                    && name == first
                    && n >= 110
                    && first[..2] == key[..2]
                    && first.ends_with(&key[key.len() - 1..]);
                let piece =
                    anchored && !caps && name == first && n >= 110 && wordpiece(&key, &first);
                // A clipped final word can lack a right-hand anchor. Accept a
                // longer form only from a full-utterance reading whose entire
                // surrounding text agrees, with a common lower-case spelling.
                let clipped = idx == 0
                    && raw == key
                    && key.len() >= 4
                    && first.starts_with(&key)
                    && (2..=5).contains(&(first.len() - key.len()))
                    && name == first
                    && n >= 140
                    && text[m.end()..]
                        .chars()
                        .filter(|c| c.is_alphanumeric())
                        .take(2)
                        .count()
                        <= 1
                    && text[..m.start()] == other[..v.start()]
                    && text[m.end()..] == other[v.end()..]
                    && text.chars().any(|c| matches!(c, '㐀'..='鿿'));
                if close || expanded(&key, &first) || piece {
                    offer(
                        name.into(),
                        idx,
                        ((strong || clipped) && !confirmed) || piece,
                    );
                }
            }
        }
        let mut eligible = choices.into_iter().filter(|(_, (_, accepted))| *accepted);
        if let Some((mut name, _)) = eligible.next()
            && eligible.next().is_none()
            && !original
                .iter()
                .any(|w| w.as_str().eq_ignore_ascii_case(&name))
        {
            if raw.starts_with(char::is_uppercase) && name.bytes().all(|b| !b.is_ascii_uppercase())
            {
                name[..1].make_ascii_uppercase()
            }
            edits.push((m.range(), name));
        }
    }
    for (range, name) in edits.into_iter().rev() {
        text.replace_range(range, &name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn restore(text: &mut String, readings: [&str; 3], reserved: &[&str]) {
        super::restore(text, readings, reserved, &[]);
    }

    #[test]
    fn missing_or_repeated_wordpiece_needs_the_whole_word_and_both_anchors() {
        assert!(wordpiece("develment", "development"));
        assert!(wordpiece("developmentment", "development"));
        assert!(!wordpiece("develop", "development"));
        assert!(!wordpiece("develer", "development"));
        assert!(!wordpiece("developmentdevelopment", "development"));
        for w in ["develment", "developmentment"] {
            let input = format!("关于 {w} 的计划");
            let correct = "关于 development 的计划";
            let mut result = input.clone();
            restore(&mut result, [&input, "", correct], &[]);
            assert_eq!(result, correct);
            for other in ["关于 development 的任务", "开始 development 的计划", ""] {
                let mut result = input.clone();
                restore(&mut result, [&input, "", other], &[]);
                assert_eq!(result, input);
            }
            for reserved in [w, "development"] {
                let mut result = input.clone();
                restore(&mut result, [&input, "", correct], &[reserved]);
                assert_eq!(result, input);
            }
        }
    }

    #[test]
    fn two_partial_readings_need_complementary_letters() {
        let original = "关于 develment 的计划";
        let other = "关于 developm 的计划";
        let mut text = original.to_owned();
        restore(&mut text, [other, "", ""], &[]);
        assert_eq!(text, "关于 development 的计划");
        for (reading, personal) in [
            (original, ""),
            ("关于 developm 的任务", ""),
            ("关于 devlment 的计划", ""),
            (other, "development"),
        ] {
            let mut text = original.to_owned();
            restore(&mut text, [reading, "", ""], &[personal]);
            assert_eq!(text, original);
        }
    }

    #[test]
    fn clipped_suffix_requires_a_matching_full_utterance() {
        let source = "今天讨论 developm。";
        let full = "今天讨论 development。";
        let mut text = source.to_owned();
        restore(&mut text, [full, "", ""], &[]);
        assert_eq!(text, full);
        for readings in [
            ["明天讨论 development。", "", ""],
            ["", full, ""],
            [full, "", source],
        ] {
            let mut text = source.to_owned();
            restore(&mut text, readings, &[]);
            assert_eq!(text, source);
        }
    }

    #[test]
    fn repeated_anchors_require_the_same_position_and_a_long_streaming_stem() {
        let original = "测试 devent 测试结果";
        let full = "测试 development 测试结果";
        let mut text = original.to_owned();
        restore(&mut text, [full, "", "测试 DEVELOP 测试结果"], &[]);
        assert_eq!(text, full);
        for witness in [
            "",
            "测试 DEVE 测试结果",
            "测试 EXAMPLE 测试 DEVELOP",
            "另外 DEVELOP 无关",
        ] {
            let mut text = original.to_owned();
            restore(&mut text, [full, "", witness], &[]);
            assert_eq!(text, original);
        }
    }

    #[test]
    fn nearby_brand_must_be_heard_in_the_same_position() {
        let source = "尝试用 nebulpad 编写";
        let spelling = "尝试用 nebulapad 编写";
        let check = |nearby: &str, readings, reserved: &[&str]| {
            let mut result = source.to_owned();
            super::restore(&mut result, readings, reserved, &[nearby]);
            result
        };
        let nearby = "文档在 NebulaPad 里打开";
        assert_eq!(
            check(nearby, [spelling, "", ""], &[]),
            "尝试用 NebulaPad 编写"
        );
        for context in [
            "",
            "之前用 nebulapad 写",
            "口令 NebulaPad",
            "路径 /opt/NebulaPad",
            "同时用 NebulaPad、NebulapAd",
        ] {
            assert_eq!(check(context, [spelling, "", ""], &[]), source);
        }
        for readings in [
            ["尝试用 nebulapad 观看", "", ""],
            [spelling, source, ""],
            ["安装 nebulapad 编写", "", ""],
            ["", "", ""],
        ] {
            assert_eq!(check(nearby, readings, &[]), source);
        }
        assert_eq!(check(nearby, [spelling, "", ""], &["NebulaPad"]), source);
    }

    #[test]
    fn two_different_fragments_must_support_one_name() {
        let other = "输入法对Gtb的识别怎么样？";
        let mut text = "输入法对GHb识别怎么样？".to_owned();
        let original = text.clone();
        restore(&mut text, [other, &original, &original], &[]);
        assert_eq!(text, original);
        restore(&mut text, [other, "", ""], &[]);
        assert_eq!(text, "输入法对GitHub识别怎么样？");
        for raw in ["GE", "ge", "GHB", "GitLab", "Ghb", "GitHub", "`GHb`"] {
            let original = format!("输入法对{raw}识别怎么样？");
            let mut text = original.clone();
            restore(&mut text, [other, "", ""], &[]);
            assert_eq!(text, original);
        }
    }

    #[test]
    fn independent_readings() {
        let mut s = String::from("开始 dital transformation");
        let other = "开始 digital transformation";
        restore(&mut s, [other, "", ""], &[]);
        assert_eq!(s, "开始 dital transformation");
        restore(&mut s, [other, "", "开始 DIGITAL TRANSFORMATION"], &[]);
        assert_eq!(s, other);
        let mut clipped = String::from("我的 agive 目标");
        restore(
            &mut clipped,
            ["提交 aggressive 计划", "提交 aggressive 计划", ""],
            &[],
        );
        assert_eq!(clipped, "我的 agive 目标");
    }

    #[test]
    fn respect_original_votes_and_position() {
        for (input, readings) in [
            ("comit code", ["comit code", "comit code", "commit code"]),
            (
                "先用 comit 工具，再用别的工具",
                ["先用 comit 工具，再用 commit 工具", "", ""],
            ),
            ("打开 comit 工具", ["下载 commit 工具", "", ""]),
            (
                "使用 comit 工具，再使用别的工具",
                ["使用其它工具，再使用 commit 工具", "", ""],
            ),
        ] {
            let mut text = input.to_owned();
            restore(&mut text, readings, &[]);
            assert_eq!(text, input);
        }
    }

    #[test]
    fn retain_literals_and_complete_words() {
        for s in [
            "账号是 comit code",
            "口令是 comit",
            "验证码是 comit",
            "我的密码是 comit",
            "打开 /tmp/comit",
            "“comit code”",
            "go ComIt code",
            "the bus station",
            "today is the date",
            "comit code and commit code",
        ] {
            let mut text = s.to_string();
            let other = s
                .replace("comit", "commit")
                .replace("ComIt", "commit")
                .replace("bus", "business")
                .replace("date", "debate");
            restore(&mut text, [&other; 3], &[]);
            assert_eq!(text, s);
        }
        for word in ["comit", "commit"] {
            let mut text = String::from("comit code");
            restore(&mut text, ["commit code"; 3], &[word]);
            assert_eq!(text, "comit code");
        }
    }

    #[test]
    fn recover_spacing_and_single_edit() {
        let mut s = String::from("这套 inhouse 系统支持 comit code");
        restore(&mut s, ["这套 in house 系统", "", "支持 COMMIT CODE"], &[]);
        assert_eq!(s, "这套 in house 系统支持 commit code");
    }
}
