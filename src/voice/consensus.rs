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

// Two clipped readings can recover a missing vowel without guessing a spelling.
fn complement<'a>(dict: &'a lexicon::Lexicon, raw: &str, alt: &str, live: &str) -> Option<&'a str> {
    if !(7..=20).contains(&raw.len())
        || live.len() + 1 != raw.len()
        || alt.len() != live.len()
        || alt == live
        || !wordpiece(alt, raw)
        || [alt, live]
            .iter()
            .any(|s| terms::established(s) || dict.canonical(s).is_some())
        || dict.lookup(alt).is_some()
    {
        return None;
    }
    let i = raw.bytes().zip(live.bytes()).position(|(a, b)| a != b)?;
    let vowels = b"aeiou";
    if !vowels.contains(&raw.as_bytes()[i]) || !vowels.contains(&live.as_bytes()[i]) {
        return None;
    }
    let full = format!("{}{}", &live[..=i], &raw[i + 1..]);
    let (name, weight) = dict.lookup(&full)?;
    (name == full
        && weight >= 140
        && wordpiece(live, name)
        && terms::ENGLISH.words.contains(name)
        && !terms::ENGLISH.names.contains(name))
    .then_some(name)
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

fn same_neighbor(
    text: &str,
    words: &[Match<'_>],
    other: &str,
    line: &[Match<'_>],
    i: usize,
) -> bool {
    [i.checked_sub(1), Some(i + 1)]
        .into_iter()
        .flatten()
        .any(|j| {
            let (Some(a), Some(b)) = (words.get(j), line.get(j)) else {
                return false;
            };
            if a.len() < 4 || !a.as_str().eq_ignore_ascii_case(b.as_str()) {
                return false;
            }
            let (l, r) = (i.min(j), i.max(j));
            let gap = text[words[l].end()..words[r].start()].trim();
            gap.len() <= 12
                && gap
                    .chars()
                    .all(|c| matches!(c, '㐀'..='鿿' | ' ' | '，' | ','))
                && gap == other[line[l].end()..line[r].start()].trim()
        })
}

fn completion<'a>(
    dict: &lexicon::Lexicon,
    text: &str,
    words: &[Match<'_>],
    pos: usize,
    readings: [&'a str; 3],
    tracks: &[Vec<Match<'a>>; 3],
) -> Option<&'a str> {
    let token = words[pos];
    let raw = token.as_str();
    let full = *tracks[0].get(pos)?;
    let name = full.as_str();
    let suffix = name.strip_prefix(raw)?;
    if !(2..=6).contains(&suffix.len())
        || !terms::ENGLISH.words.contains(name)
        || terms::ENGLISH.names.contains(name)
        || terms::protected_english(name, &[])
        || dict.canonical(name).is_some_and(|word| word != name)
        || words.iter().any(|w| w.as_str().eq_ignore_ascii_case(name))
        || !text.chars().any(|c| matches!(c, '㐀'..='鿿'))
        || !same_neighbor(text, words, readings[0], &tracks[0], pos)
    {
        return None;
    }
    let here = context(text, token.range());
    if here != context(readings[0], full.range()) {
        return None;
    }
    let mut supported = false;
    for w in &tracks[2] {
        if aligned(here, context(readings[2], w.range())) {
            if !w.as_str().eq_ignore_ascii_case(name) {
                return None;
            }
            supported = true;
        }
    }
    supported.then_some(name)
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

// A stutter at the split can leave one extra letter in an otherwise intact compound.
fn compound<'a>(
    dict: &'a lexicon::Lexicon,
    text: &str,
    pair: &[Match<'_>],
    witness: &str,
    heard: &[Match<'_>],
    reserved: &[&str],
) -> Option<&'a str> {
    let (&left, &right) = (pair.first()?, pair.get(1)?);
    let (a, b) = (left.as_str(), right.as_str());
    if a.len() < 4
        || b.len() < 3
        || a.len() + b.len() > 21
        || !a.bytes().chain(b.bytes()).all(|c| c.is_ascii_lowercase())
        || a.as_bytes()[a.len() - 2] != a.as_bytes()[a.len() - 1]
        || &text[left.end()..right.start()] != " "
        || !terms::ENGLISH.words.contains(b)
    {
        return None;
    }
    let full = format!("{}{b}", &a[..a.len() - 1]);
    let (name, weight) = dict.lookup(&full)?;
    if weight < 100
        || name != full
        || !terms::ENGLISH.words.contains(name)
        || terms::custom(name, reserved)
    {
        return None;
    }
    let here = context(text, left.start()..right.end());
    let mut heard = heard.iter().filter(|v| {
        v.as_str().eq_ignore_ascii_case(name) && aligned(here, context(witness, v.range()))
    });
    heard.next()?;
    heard.next().is_none().then_some(name)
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
    let mut edits: Vec<(Range<usize>, String)> = vec![];
    let original = tokens(text, reserved);
    for (position, &m) in original.iter().enumerate() {
        if edits.last().is_some_and(|(span, _)| span.end > m.start()) {
            continue;
        }
        let raw = m.as_str();
        let key = raw.to_ascii_lowercase();
        let caps = raw.bytes().all(|b| b.is_ascii_uppercase());
        if key.len() < 3
            || dict.canonical(&key).is_some()
            || terms::established(&key)
            || terms::ENGLISH.acronyms.contains(&key)
        {
            continue;
        }
        let here = context(text, m.range());
        let known = dict.lookup(&key);
        if raw == key
            && (4..=12).contains(&key.len())
            && known.is_none_or(|(_, weight)| weight < 80)
            && let Some(name) = completion(&dict, text, &original, position, readings, &tracks)
        {
            edits.push((m.range(), name.to_owned()));
            continue;
        }
        if known.is_some() {
            continue;
        }
        if let Some(name) = compound(
            &dict,
            text,
            &original[position..],
            readings[2],
            &tracks[2],
            reserved,
        ) {
            edits.push((m.start()..original[position + 1].end(), name.to_owned()));
            continue;
        }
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
        if [here.0, here.1].iter().all(|s| {
            s.is_empty()
                || text[..m.start()]
                    .matches(*s)
                    .chain(text[m.end()..].matches(*s))
                    .nth(1)
                    .is_some()
        }) && here != ("", "")
        {
            continue;
        }
        let confirmed = tracks.iter().enumerate().any(|(i, line)| {
            line.iter().any(|v| {
                v.as_str().eq_ignore_ascii_case(raw)
                    && aligned(here, context(readings[i], v.range()))
            })
        });
        if caps {
            if !confirmed
                && (3..=6).contains(&key.len())
                && let Some(candidate) = tracks[0].get(position)
                && let Some(live) = tracks[2].get(position)
                && candidate.as_str() == live.as_str()
                && candidate.len() == key.len()
                && candidate.as_str().bytes().all(|c| c.is_ascii_uppercase())
                && candidate
                    .as_str()
                    .bytes()
                    .zip(raw.bytes())
                    .filter(|(a, b)| a != b)
                    .count()
                    == 1
                && dict
                    .lookup(&candidate.as_str().to_ascii_lowercase())
                    .is_some_and(|(name, _)| name == candidate.as_str())
                && here.1.chars().count() == 2
                && here.1.chars().all(|c| matches!(c, '㐀'..='鿿'))
                && context(readings[0], candidate.range()).1 == here.1
                && context(readings[2], live.range()).1 == here.1
                && !original
                    .iter()
                    .any(|w| w.as_str().eq_ignore_ascii_case(candidate.as_str()))
            {
                edits.push((m.range(), candidate.as_str().to_owned()));
            }
            continue;
        }
        if raw[1..] != key[1..] {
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
                let there = context(other, v.range());
                let anchored =
                    here == there && here.0.chars().count() == 2 && here.1.chars().count() == 2;
                let close = terms::one_edit(&key, &first);
                // An independent stream can corroborate a whole two-word phrase.
                if idx == 2
                    && j == position
                    && raw == key
                    && close
                    && key.len() >= 4
                    && first.len() >= 5
                    && first.starts_with(&key[..2])
                    && first.ends_with(&key[key.len() - 2..])
                    && here.0.eq_ignore_ascii_case(there.0)
                    && let (Some(a), Some(b)) = (original.get(position + 1), line.get(j + 1))
                    && a.len() >= 3
                    && a.as_str().eq_ignore_ascii_case(b.as_str())
                    && text[m.end()..a.start()].trim().is_empty()
                    && other[v.end()..b.start()].trim().is_empty()
                    && terms::ENGLISH.words.contains(&first)
                    && !terms::ENGLISH.names.contains(&first)
                    && dict.canonical(&first).is_none_or(|name| name == first)
                    && text.chars().any(|c| matches!(c, '㐀'..='鿿'))
                {
                    offer(first.clone(), idx, true);
                }
                // The document may confirm the casing of a rare name, but the
                // full spelling must also occur in an aligned acoustic reading.
                if !confirmed
                    && key.len() >= 4
                    && aligned(here, there)
                    && (close || wordpiece(&key, &first))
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
                    let gap = |c: char| !c.is_alphanumeric();
                    if idx == 2
                        && j == position
                        && !confirmed
                        && raw == key
                        && here.0.chars().count() == 2
                        && here.0.chars().all(|c| matches!(c, '㐀'..='鿿'))
                        && here.0 == there.0
                        && aligned(here, there)
                        && let Some(alt) = tracks[0].get(position)
                        && context(readings[0].trim_end_matches(gap), alt.range())
                            == context(other.trim_end_matches(gap), v.range())
                        && let Some(full) = complement(&dict, &key, alt.as_str(), &first)
                        && !terms::custom(full, reserved)
                    {
                        offer(full.into(), idx, true);
                    }
                    if anchored
                        && let Some(full) = combine(&dict, &key, &first)
                        && !terms::custom(full, reserved)
                    {
                        offer(full.into(), idx, true);
                    }
                    continue;
                };
                if n >= 100
                    && key.starts_with(&first)
                    && let Some(&next) = line.get(j + 1)
                    && &other[v.end()..next.start()] == " "
                    && key[first.len()..].eq_ignore_ascii_case(next.as_str())
                    && !next.as_str().eq_ignore_ascii_case(name)
                    && let Some((second, 100..)) = dict.lookup(&key[first.len()..])
                    && aligned(here, context(other, v.start()..next.end()))
                {
                    let spacing = idx == 0
                        && j == position
                        && line.len() == original.len() + 1
                        && raw == key
                        && v.as_str() == name
                        && next.as_str() == second
                        && !terms::protected_english(name, reserved)
                        && !terms::protected_english(second, reserved)
                        && here.0.chars().count() == 2
                        && here.1.chars().count() == 2
                        && here == context(other, v.start()..next.end())
                        && tracks[2].iter().any(|w| {
                            w.as_str().eq_ignore_ascii_case(raw)
                                && context(readings[2], w.range()) == here
                        });
                    offer(format!("{name} {second}"), idx, !confirmed || spacing);
                }
                if name.len() < 3 || terms::ENGLISH.names.contains(&first) || !aligned(here, there)
                {
                    continue;
                }
                let strong = close
                    && key.len() >= 4
                    && first.len() >= 5
                    && name == first
                    && n >= 110
                    && first[..2] == key[..2]
                    && first.ends_with(&key[key.len() - 1..]);
                let piece = anchored && name == first && n >= 110 && wordpiece(&key, &first);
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
                if confirmed
                    && first.starts_with(&key)
                    && (raw != key || here.1.starts_with(|c: char| c.is_ascii_digit()))
                {
                    continue;
                }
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
    fn two_distinct_clips_can_confirm_a_reconstructed_word() {
        let text = "结果是 pasitive。";
        let alt = "结果是 paitive 的。";
        let live = "结果是 POSTIVE 的";
        for (second, stream, reserved, expected) in [
            (alt, live, &[][..], "结果是 positive。"),
            (alt, live, &["pasitive"][..], text),
            (alt, live, &["positive"][..], text),
            (text, live, &[], text),
            (alt, "结果是 NAGTIVE 的", &[], text),
            (alt, "结果为 POSTIVE 的", &[], text),
            (alt, "结果是 POSTIVE 吗", &[], text),
            ("可能是 paitive 的", live, &[], text),
            ("结果是 positive 的", live, &[], text),
        ] {
            let mut s = text.to_owned();
            restore(&mut s, [second, "", stream], reserved);
            assert_eq!(s, expected, "{second} / {stream}");
        }
        for original in [
            "结果是 Pasitive。",
            "结果是 pasitive.txt",
            "变量是 pasitive。",
        ] {
            let mut s = original.to_owned();
            restore(&mut s, [alt, "", live], &[]);
            assert_eq!(s, original);
        }
        let mut s = "觉得 optamistic 吗".to_owned();
        restore(&mut s, ["觉得 optaistic 吗", "", "觉得 OPTIMSTIC 吗"], &[]);
        assert_eq!(s, "觉得 optimistic 吗");
    }

    #[test]
    fn clipped_stems_need_a_stable_neighbor_and_independent_context() {
        let raw = "请看 rese topic 的内容";
        let full = "请看 research topic 的内容";
        for (other, local, live, reserved, expected) in [
            (full, raw, "", &[][..], raw),
            (full, raw, "请看 RESET TOPIC", &[], raw),
            (full, raw, "请看 RESERVE TOPIC", &[], raw),
            (full, "", "请看 RESEARCH TOPIC", &[], full),
            (full, "", "", &[], raw),
            (full, "", "完全无关的内容", &[], raw),
            (full, raw, "请看 RESE TOPIC", &[], raw),
            (full, raw, "请看 RESEARCH TOPIC", &["rese"], raw),
            (full, raw, "请看 RESEARCH TOPIC", &["research"], raw),
            ("请看 research topic.js 的内容", raw, "", &[], raw),
            ("请看 research topic 的内容", "请看 rese 报告", "", &[], raw),
            ("请看 research tools 的内容", raw, "", &[], raw),
            ("请看 research 42 topic 的内容", raw, "", &[], raw),
        ] {
            let mut s = raw.to_owned();
            restore(&mut s, [other, local, live], reserved);
            assert_eq!(s, expected, "{other} {local} {live}");
        }
        for (raw, full) in [
            ("请看 work topic", "请看 working topic"),
            ("请看 Rese topic", "请看 research topic"),
            ("请看 rese.js topic", "请看 research.js topic"),
            ("请看 rese 42 topic", "请看 research 42 topic"),
        ] {
            let mut s = raw.to_owned();
            restore(&mut s, [full, raw, full], &[]);
            assert_eq!(s, raw);
        }
    }

    #[test]
    fn two_readings_can_complete_a_weak_dictionary_entry() {
        let mut s = "从 ment issue 的角度来看".to_owned();
        let full = "从 mental issue 的角度来看";
        let local = s.clone();
        restore(&mut s, [full, &local, "从 MENTAL ISSUE 角度来看"], &[]);
        assert_eq!(s, full);
    }

    #[test]
    fn a_single_longer_reading_cannot_override_a_technical_phrase() {
        let raw = "请把这个 repo 里的 settings 发一下";
        let full = "请把这个 report 里的 settings 发一下";
        for live in [
            "请把这个里的 SETTINGS 发一下",
            "请把这个 REPO 目录里的 SETTINGS 发一下",
            "请把这个 REPOSITORY 目录里的设置发一下",
        ] {
            let mut s = raw.to_owned();
            restore(&mut s, [full, "", live], &[]);
            assert_eq!(s, raw);
        }
        for (raw, full) in [
            ("请把这个 repo clone 下来", "请把这个 report clone 下来"),
            ("这行 impl trait 的实现", "这行 implement trait 的实现"),
        ] {
            let mut s = raw.to_owned();
            restore(&mut s, [full, raw, ""], &[]);
            assert_eq!(s, raw);
        }
    }

    #[test]
    fn next_word_must_be_complete_and_in_position() {
        let original = "请演示 projct setup 的做法";
        for (stream, expected) in [
            ("请演示 PROJECT SETUP 的做法", "请演示 project setup 的做法"),
            ("请演示 PROJECT SERVER 的做法", original),
            ("请演示 PROJECT SETUP-LAB 的做法", original),
            ("请演示 PROJECT SETUP.js 的做法", original),
            ("请演示 PROJECT，SETUP 的做法", original),
            ("先读 POST 再演示 PROJECT SETUP 的做法", original),
            ("请讨论 PROJECT SETUP 的做法", original),
            ("请演示 PROJECT 的做法", original),
        ] {
            let mut s = original.to_owned();
            restore(&mut s, [original, "", stream], &[]);
            assert_eq!(s, expected, "{stream}");
        }
    }

    #[test]
    fn streaming_word_cannot_change_name_endings() {
        for (text, stream) in [
            ("他用 flink job", "他用 FLING JOB"),
            ("运行 pixi install", "运行 PIXIE INSTALL"),
        ] {
            let mut s = text.to_owned();
            restore(&mut s, [text, "", stream], &[]);
            assert_eq!(s, text);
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
    fn only_a_second_stream_can_rejoin_a_stuttered_compound() {
        let raw = "今天的 sunn light 很亮";
        let live = "今天的 SUNLIGHT 很亮";
        let mut text = raw.to_owned();
        restore(&mut text, ["", "", live], &[]);
        assert_eq!(text, "今天的 sunlight 很亮");
        for (s, witness, personal) in [
            ("今天的 sun light 很亮", live, ""),
            ("今天的 sunn。light 很亮", live, ""),
            ("仓库名是 sunn light 很亮", "仓库名是 SUNLIGHT 很亮", ""),
            (raw, "其他的 SUNLIGHT 太强", ""),
            (raw, live, "sunlight"),
            (raw, live, "sunn"),
        ] {
            let mut text = s.to_owned();
            restore(&mut text, ["", "", witness], &[personal]);
            assert_eq!(text, s);
        }
    }

    #[test]
    fn acronyms_need_two_witnesses_at_the_same_boundary() {
        let raw = "这里用 GDU 加速";
        let full = "这里用 GPU 加速";
        let mut text = raw.to_owned();
        restore(&mut text, [full, "", full], &[]);
        assert_eq!(text, full);
        for (tracks, personal) in [
            ([full, full, ""], ""),
            ([full, "", "这里用 GPU 算法"], ""),
            ([full, raw, full], ""),
            ([full, "", full], "GDU"),
            ([full, "", full], "GPU"),
        ] {
            let mut text = raw.to_owned();
            restore(&mut text, tracks, &[personal]);
            assert_eq!(text, raw);
        }
    }

    #[test]
    fn streaming_can_confirm_letters_without_confirming_word_boundaries() {
        let split = "这套 in house 系统";
        let mut s = String::from("这套 inhouse 系统");
        restore(&mut s, [split, "", "这套 INHOUSE 系统"], &[]);
        assert_eq!(s, split);
        for (raw, other, live) in [
            ("这套 inHouse 系统", split, "这套 INHOUSE 系统"),
            ("这套 inhouse 系统", split, "这套 INHOUSE"),
            (
                "这套 notreally 系统",
                "这套 not really 系统",
                "这套 NOTREALLY 系统",
            ),
        ] {
            let mut text = raw.to_owned();
            restore(&mut text, [other, "", live], &[]);
            assert_eq!(text, raw);
        }
    }

    #[test]
    fn recover_spacing_and_single_edit() {
        let mut s = String::from("这套 inhouse 系统支持 comit code");
        restore(&mut s, ["这套 in house 系统", "", "支持 COMMIT CODE"], &[]);
        assert_eq!(s, "这套 in house 系统支持 commit code");
    }
}
