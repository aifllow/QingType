pub(super) use super::ime::Sentences;
use super::{Choice, Mode, PAGE, Reading, han, protected};
use std::sync::LazyLock;

pub(super) fn quantities_match(primary: &str, first: &str, isolated: bool) -> bool {
    static QUANTITY: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"(?:第|周|星期|礼拜)?[〇零幺一二三四五六七八九十百千万亿两]+(?:小时|分钟|公斤|公里|[年个月日号周天时点分秒元角块岁次件份张位台层页斤米吨])?").unwrap()
    });
    QUANTITY.find_iter(primary).all(|m| {
        (!isolated && m.as_str().chars().count() == 1) || first.get(m.range()) == Some(m.as_str())
    })
}

fn single_digit(primary: &str, first: &str) -> bool {
    if super::markers()
        .find_iter(primary)
        .any(|m| first.get(m.range()) != Some(m.as_str()))
    {
        return false;
    }
    let mut added = super::markers()
        .find_iter(first)
        .filter(|m| primary.get(m.range()) != Some(m.as_str()));
    let Some(m) = added.next() else {
        return false;
    };
    const DIGITS: &str = "〇零幺一二三四五六七八九十百千万亿两";
    let left = first[..m.start()].chars().next_back();
    let right = first[m.end()..].chars().next();
    added.next().is_none()
        && DIGITS.contains(m.as_str())
        && ![left, right]
            .into_iter()
            .flatten()
            .any(|c| DIGITS.contains(c))
        && (left.is_some() && left == primary.get(..m.start()).and_then(|s| s.chars().next_back())
            || right.is_some() && right == primary.get(m.end()..).and_then(|s| s.chars().next()))
}

fn keep_native(primary: &str, first: &str, second: Option<&str>, n: usize, margin: f32) -> bool {
    if primary == first || n == 4 && margin < 0.65 || n > 8 && margin < 0.3 {
        return true;
    }
    if !quantities_match(primary, first, true) {
        return true;
    }
    let before = protected(primary);
    let after = protected(first);
    if before != after {
        let mut remaining = after.iter();
        if margin <= 0.
            || !before.iter().all(|w| remaining.any(|s| s == w))
            || n >= 8
                && (margin < 0.5 || second.is_none_or(|w| protected(w) != after))
                && !(margin >= 0.8 && single_digit(primary, first))
        {
            return true;
        }
    }
    drops_phrase(primary, first)
}

pub(super) fn drops_phrase(primary: &str, first: &str) -> bool {
    static PHRASES: LazyLock<Vec<&str>> =
        LazyLock::new(|| super::pinyin::phrases().map(|(word, _, _)| word).collect());
    PHRASES.iter().any(|&w| {
        primary.contains(w)
            && primary
                .match_indices(w)
                .any(|(i, _)| first.get(i..i + w.len()) != Some(w))
    })
}

const WINDOW: usize = 16;

fn window(hint: &str) -> String {
    let end = hint
        .match_indices(' ')
        .nth(WINDOW - 1)
        .map_or(hint.len(), |(i, _)| i);
    hint[..end].replace(' ', "'")
}

fn aligned(sound: &str, raw: &str, n: usize) -> bool {
    sound.split('\'').count() == n && sound.bytes().filter(|b| *b != b'\'').eq(raw.bytes())
}

fn agreement<'a>(mut paths: impl Iterator<Item = &'a str>) -> u16 {
    let mut seen = [""; PAGE];
    let mut mask = 0;
    for i in 0..PAGE {
        let Some(path) = paths.next() else { return 0 };
        if seen[..i].contains(&path) || i > 0 && seen[0].len() != path.len() {
            return 0;
        }
        seen[i] = path;
    }
    let units = seen.map(|s| s.as_bytes().as_chunks::<3>().0);
    for (j, unit) in units[0].iter().take(WINDOW).enumerate() {
        if units[1..].iter().all(|row| row[j] == *unit) {
            mask |= 1 << j;
        }
    }
    mask
}

// The character model handles isolated disagreements. Require a full beam for adjacent ones.
fn complete_spans(base: &str, paths: &[&str], margin: f32) -> Option<String> {
    if paths.len() < PAGE
        || !margin.is_finite()
        || margin < 0.90
        || !han(base)
        || paths[..PAGE]
            .iter()
            .any(|v| v.len() != base.len() || !han(v))
    {
        return None;
    }
    let width = '字'.len_utf8();
    let lead = paths[0];
    let agrees = |i: usize| {
        let piece = i * width..(i + 1) * width;
        base[piece.clone()] != lead[piece.clone()]
            && paths[1..PAGE]
                .iter()
                .all(|p| p[piece.clone()] == lead[piece.clone()])
    };
    let mut proposed = None;
    let n = base.len() / width;
    for j in 1..n {
        if agrees(j - 1) && agrees(j) {
            let span = (j - 1) * width..(j + 1) * width;
            proposed
                .get_or_insert_with(|| base.to_owned())
                .replace_range(span.clone(), &lead[span]);
        }
    }
    proposed.filter(|text| super::preserves_markers(base, text))
}

fn merge_paths(choices: &mut Vec<Choice>, hint: &str, paths: &[&str], margin: f32, promote: bool) {
    let top = &choices[0];
    let mode = top.mode;
    if paths.is_empty()
        || choices.len() <= PAGE
        || choices
            .iter()
            .take(PAGE)
            .any(|c| !c.contextual.is_empty() || c.mode != mode || c.shared)
    {
        return;
    }
    if promote
        && choices.iter().take(PAGE).all(|c| c.corrected.is_empty())
        && let Some(text) = complete_spans(&top.text, paths, margin)
        && !drops_phrase(&top.text, &text)
    {
        super::contrast::choose(choices, text, hint, true);
        return;
    }
    let mut slot = choices
        .iter()
        .take(PAGE)
        .rposition(|c| !c.corrected.is_empty())
        .map_or(3, |j| (j + 1).max(3));
    if slot < PAGE && paths.contains(&choices[slot].text.as_str()) {
        slot += 1;
    }
    for text in paths {
        if slot >= PAGE {
            break;
        }
        if let Some(i) = choices.iter().position(|c| c.text == *text)
            && i >= slot
            && choices[i].mode == mode
            && !choices[i].shared
            && choices[i].corrected.is_empty()
            && !choices[i].alternate_split
            && choices[i].contextual.is_empty()
        {
            if i > slot && slot + 1 == PAGE && margin < 0.5 {
                let distance = |s: &str| {
                    choices[0]
                        .text
                        .chars()
                        .zip(s.chars())
                        .filter(|(a, b)| a != b)
                        .count()
                };
                if distance(text) >= distance(&choices[slot].text) {
                    break;
                }
            }
            choices[slot..=i].rotate_right(1);
            slot += 1;
        }
    }
}

#[derive(Default)]
pub(super) struct Review {
    pub agreed: bool,
    pub margin: Option<f32>,
    pub votes: u16,
    reserve: Option<String>,
}

impl Review {
    pub fn supplement(self, reading: &mut Reading) {
        if let Some(text) = self.reserve
            && let Some(tail) = reading.choices.get(PAGE - 2..PAGE)
            && tail
                .iter()
                .all(|c| matches!(c.span, super::Span::Native(_)) && c.text.chars().count() < 4)
            && !reading.choices.iter().any(|c| c.text == text)
        {
            reading
                .choices
                .insert(PAGE - 1, Choice::new(text, reading.mode));
        }
    }
}

impl Sentences {
    pub(super) fn prepare(&mut self, keys: &str, mode: Mode, hint: &str) {
        match hint.split_whitespace().take(WINDOW + 1).count() {
            4..=WINDOW if mode == Mode::Full && !keys.is_empty() => self.prefetch(keys),
            4.. => self.prefetch(&window(hint)),
            _ => (),
        }
    }

    pub(super) fn extend(
        &mut self,
        raw: &str,
        hint: &str,
        choices: &mut Vec<Choice>,
        uer: Option<(&super::Model, &mut super::Decoder)>,
    ) {
        let canonical = window(hint);
        let n = choices[0].text.chars().count();
        let count = n.min(WINDOW);
        let mode = choices[0].mode;
        let mut pos = choices
            .iter()
            .take(PAGE)
            .rposition(|c| !c.corrected.is_empty() || c.mode != mode || c.text.chars().count() == n)
            .unwrap_or(0)
            + 1;
        if pos >= PAGE && (uer.is_none() || n > WINDOW) {
            return;
        }
        let mut buf = [0; 1024];
        let mut review = None;
        let resplit = mode == Mode::Full && n <= WINDOW && !raw.is_empty() && !raw.contains('\'');
        let code = if resplit { raw } else { &canonical };
        let mut backups = Vec::new();
        let mut next_page = Vec::new();
        let mut paths = self.decode(code, &mut buf).peekable();
        let eligible = uer.is_some() && n <= WINDOW;
        let mut candidates = Vec::new();
        let mut fixed = [0; 1024];
        // Compare scores within the original split when a rival boundary wins.
        let original = if resplit
            && uer.is_some()
            && paths.peek().is_some_and(|(_, sound)| *sound != canonical)
        {
            self.decode(&canonical, &mut fixed).next()
        } else {
            None
        };
        let mut unanimous = original.is_none();
        for (index, (text, sound)) in original.into_iter().chain(paths).enumerate() {
            let alternate = sound != canonical;
            if !han(text)
                || text.chars().count() != count
                || alternate && (!resplit || !aligned(sound, raw, n))
            {
                continue;
            }
            let first = &choices[0].text;
            // A continuation keeps the native tail and must match the last two characters at the join.
            let Some((prefix, tail)) = first.split_at_checked(text.len()) else {
                continue;
            };
            if !tail.is_empty() && !text.chars().rev().take(2).eq(prefix.chars().rev().take(2)) {
                continue;
            }
            let full = text.to_owned() + tail;
            let compatible = super::preserves_markers(first, &full);
            if alternate || !compatible {
                if n <= WINDOW
                    && !drops_phrase(first, &full)
                    && (compatible
                        || quantities_match(first, &full, true) && single_digit(first, &full))
                {
                    let mut choice = Choice::new(full, mode);
                    choice.alternate_split = alternate;
                    backups.push(choice);
                }
                continue;
            }
            if eligible && candidates.len() < PAGE && !candidates.contains(&text) {
                unanimous &= index == candidates.len();
                candidates.push(text);
            }
            let found = choices.iter().position(|c| c.text == full);
            let target = found.unwrap_or(pos);
            if found.is_none() {
                if pos < PAGE {
                    choices.insert(pos, Choice::new(full, mode));
                    pos += 1;
                } else if n <= WINDOW && !drops_phrase(first, &full) {
                    next_page.push(Choice::new(full, mode));
                }
            }
            if index == 0 && n <= WINDOW && (1..PAGE).contains(&target) {
                review = Some(target);
            }
            if pos == PAGE
                && (n > WINDOW || next_page.len() >= 3 && (!eligible || candidates.len() == PAGE))
            {
                break;
            }
        }
        let before_review = review.map(|_| choices[0].text.clone());
        let supported = if let (Some((model, decoder)), Some(index)) = (uer, review) {
            let votes = if unanimous {
                agreement(candidates.iter().copied())
            } else {
                0
            };
            model.review(choices, index, Some(self.margin), hint, decoder, votes)
        } else {
            false
        };
        // Alternate boundaries and restored digits require explicit selection.
        for choice in backups {
            if !choices.iter().any(|c| c.text == choice.text) {
                choices.insert(pos, choice);
                pos += 1;
            }
        }
        // Keep the first two prefix choices within reach on the second page.
        let slot = pos
            .max(PAGE + 2)
            .min(choices.len().saturating_sub(1))
            .max(PAGE);
        for choice in next_page.into_iter().rev() {
            if !choices.iter().any(|c| c.text == choice.text) {
                choices.insert(slot, choice);
            }
        }
        if eligible && before_review.is_none_or(|old| choices[0].text == old) {
            merge_paths(
                choices,
                hint,
                &candidates,
                self.margin,
                unanimous && supported,
            );
        }
    }

    pub(super) fn combine(&mut self, raw: &str, r: &mut Reading, neural: bool) -> Review {
        let n = r.hint.split_whitespace().count();
        if !(4..=12).contains(&n) || r.choices[0].text.chars().count() != n {
            return Review::default();
        }
        let canonical = r.hint.replace(' ', "'");
        let code = if r.mode == Mode::Full {
            raw
        } else {
            &canonical
        };
        let resplit = r.mode == Mode::Full && !raw.contains('\'');
        let mut buf = [0; 1024];
        let mut lead = None;
        let mut reserve = None;
        let mut lines = Vec::with_capacity(PAGE + 1);
        for (i, (text, sound)) in self.decode(code, &mut buf).enumerate() {
            let alternate = sound != canonical;
            if !han(text)
                || text.chars().count() != n
                || alternate && (!resplit || !aligned(sound, raw, n))
            {
                continue;
            }
            if i == 0 {
                lead = Some(self.margin);
            }
            if n == 4 && !lines.is_empty() {
                if !alternate
                    && !r.choices.iter().any(|c| c.text == text)
                    && super::preserves_markers(&r.choices[0].text, text)
                {
                    reserve = Some(text.to_owned());
                    break;
                }
                continue;
            }
            lines.push((text, alternate));
            if n == 4
                && (alternate
                    || !r.complete
                    || neural
                    || r.choices
                        .get(PAGE - 2)
                        .is_none_or(|c| !matches!(c.span, super::Span::Native(_))))
            {
                break;
            }
        }
        let Some(&(first, alternate)) = lines.first() else {
            return Review::default();
        };
        let primary = &r.choices[0].text;
        let agreed = first == primary;
        let margin = lead.unwrap_or_default();
        let keep = keep_native(primary, first, lines.get(1).map(|p| p.0), n, margin);
        let limit = if neural { 10 } else { PAGE };
        // The native sentence stays in the first two slots. A duplicate only
        // reserves room for another full sentence, never a partial selection.
        let mut next = usize::from(keep);
        for &(text, alternate) in &lines {
            if next >= limit {
                break;
            }
            if r.choices.iter().take(next).any(|c| c.text == text) {
                if let Some(c) = r.choices.get(next)
                    && c.text.chars().count() == n
                    && ((!agreed && margin >= 0.5) || lines.iter().any(|&(w, _)| c.text == w))
                {
                    next += 1;
                }
                continue;
            }
            r.choices.retain(|c| c.text != text);
            let mut choice = Choice::new(text.into(), r.mode);
            choice.alternate_split = alternate;
            r.choices.insert(next.min(r.choices.len()), choice);
            next = (next + 1).max(2);
        }
        let votes = if keep && !agreed && lead.is_some() && n >= 10 {
            agreement(lines.iter().take_while(|l| !l.1).map(|l| l.0))
        } else {
            0
        };
        Review {
            agreed: agreed && n > 4,
            margin: lead.filter(|_| !alternate),
            votes,
            reserve,
        }
    }
}

#[test]
fn only_restore_an_isolated_digit_with_local_support() {
    assert!(!single_digit("甲乙丙", "丁一戊"));
    let native = "距离目的地还有是公里";
    let other = "距离目的地还有十公里";
    assert!(!keep_native(native, other, Some(native), 10, 1.));
    assert!(keep_native(native, other, Some(native), 10, 0.6));
    for (native, other) in [
        ("本次行程还有是一公里", "本次行程还有十一公里"),
        ("请把钱存进银行卡", "请八千存进银行卡"),
        ("明天上午先补发文件", "明天上午先不发文件"),
    ] {
        assert!(keep_native(
            native,
            other,
            Some(native),
            native.chars().count(),
            2.
        ));
    }
}

#[test]
fn ties_cannot_introduce_protected_words() {
    for (native, other) in [("不是诗歌而", "不是诗歌二"), ("先补发文件", "先不发文件")]
    {
        assert!(keep_native(native, other, None, 5, 0.));
    }
}

#[test]
fn preserves_ordered_marks_even_with_a_large_gap() {
    for (native, other) in [
        ("周一下午三点", "周三下午一点"),
        ("总计三十三元", "总计三十元钱"),
        ("请转三十元", "请转三十园"),
        ("电话三七二", "电话十七二"),
        ("下午三点钟", "下午三典钟"),
        ("不要取消预订", "需要取消预订"),
        ("第七次会议", "地七次会议"),
    ] {
        assert!(keep_native(
            native,
            other,
            Some(other),
            native.chars().count(),
            2.
        ));
    }
}
#[test]
fn both_layouts_use_the_same_syllables() {
    let mut model = Sentences::new(PAGE as u32).expect("整句语言模型不可用");
    for mode in [Mode::Double, Mode::Full] {
        let mut reading = Reading {
            mode,
            n: 10,
            complete: true,
            hint: "liu dian ban chu fa".into(),
            choices: vec![Choice::new("六点半处罚".into(), mode)],
        };
        model.combine("liudianbanchufa", &mut reading, false);
        assert!(reading.choices.iter().any(|c| c.text == "六点半出发"));
        let original = reading.choices[0].clone();
        reading.choices = vec![original.clone(), Choice::new("六点".into(), mode)];
        model.combine("liudianbanchufa", &mut reading, false);
        assert_eq!(reading.choices[0].text, original.text);
        assert_eq!(reading.choices[1].text.chars().count(), 5);
        assert_eq!(
            reading
                .choices
                .iter()
                .filter(|c| c.text == original.text)
                .count(),
            1
        );
        assert!(reading.choices.iter().any(|c| c.text == "六点"));
    }
}

#[test]
fn long_sentences_preserve_full_choices_and_corrections() {
    let mut model = Sentences::open(PAGE as u32, true).unwrap();
    let hint = "qing ba ming tian xia wu de hui yi shi jian fa gei wo";
    for mode in [Mode::Full, Mode::Double] {
        let mut choices = [
            "请把明天下午的会议时间发给窝",
            "请把明天下午的会议时间发给握",
            "请把明天下午的会意时间发给我",
            "请把",
            "请",
        ]
        .map(|s| Choice::new(s.into(), mode))
        .to_vec();
        choices[2].corrected = "correction".into();
        let old = choices.clone();
        model.prepare("", mode, hint);
        model.extend("", hint, &mut choices, None);
        assert!(choices[..3].iter().zip(&old).all(|(a, b)| a.text == b.text));
        assert!(
            choices
                .iter()
                .take(PAGE)
                .any(|c| c.text == "请把明天下午的会议时间发给我" && c.mode == mode)
        );
        assert_eq!(choices.last().unwrap().text, "请");
    }
}

#[test]
fn a_single_cpu_keeps_whole_sentence_choices() {
    let mut decoder = Sentences::open(PAGE as u32, false).unwrap();
    let mut choices = vec![Choice::new(
        "请把明天下午的会议时间发给窝".into(),
        Mode::Full,
    )];
    decoder.extend(
        "",
        "qing ba ming tian xia wu de hui yi shi jian fa gei wo",
        &mut choices,
        None,
    );
    assert!(
        choices
            .iter()
            .any(|c| c.text == "请把明天下午的会议时间发给我")
    );
}

#[test]
fn a_long_resplit_consumes_exact_keys_and_preserves_the_original() {
    let mut model = Sentences::open(PAGE as u32, false).unwrap();
    let hint = "ni kai zhe dian shi zen me nen gan xin xue xi ne";
    let native = "你开着电视怎么嫩甘心学习呢";
    let raw = hint.replace(' ', "");
    for (mode, keys, split) in [
        (Mode::Full, raw, true),
        (Mode::Full, hint.replace(' ', "'"), false),
        (Mode::Double, String::new(), false),
    ] {
        let mut choices = vec![Choice::new(native.into(), mode)];
        model.extend(&keys, hint, &mut choices, None);
        assert_eq!(choices[0].text, native);
        assert_eq!(
            choices
                .iter()
                .any(|c| c.alternate_split && c.text == "你开着电视怎么能安心学习呢"),
            split
        );
    }
}

#[test]
fn consensus_cannot_remove_a_prohibition() {
    assert!(drops_phrase(
        "请核实附件和附件里的日期",
        "请核实福建和附件里的日期"
    ));
    let paths = ["清污作业时打开这个电源开关"; PAGE];
    assert_eq!(
        complete_spans("请勿作业时打开这个电源开关", &paths, 1.),
        None
    );
}

#[test]
fn adjacent_changes_need_strong_context_and_all_paths() {
    let base = "每份福建已收到";
    let mut paths = [
        "每份附件已收到",
        "每份附件已收道",
        "每份附件已收倒",
        "每份附件已手到",
        "每份附件以收到",
    ];
    assert_eq!(
        complete_spans(base, &paths, 1.).as_deref(),
        Some("每份附件已收到")
    );
    assert_eq!(complete_spans(base, &paths[..4], 1.), None);
    assert_eq!(complete_spans(base, &paths, 0.5), None);
    assert_eq!(complete_spans("每份福件已收到", &paths, 1.), None);
    paths[4] = "每份福件已收到";
    assert_eq!(complete_spans(base, &paths, 1.), None);
    paths[4] = "缺字";
    assert_eq!(complete_spans(base, &paths, 1.), None);
}

#[test]
fn restore_full_paths_without_losing_explicit_choices() {
    let mut choices = ["首选", "次选", "纠正", "保留", "原文", "补回", "备选"]
        .map(|v| Choice::new(v.into(), Mode::Full))
        .to_vec();
    choices[2].corrected = "jiuzheng".into();
    choices[5].shared = true;
    merge_paths(&mut choices, "", &["补回", "备选", "保留"], 1., false);
    assert_eq!(
        choices.iter().map(|v| v.text.as_str()).collect::<Vec<_>>(),
        ["首选", "次选", "纠正", "保留", "备选", "原文", "补回"]
    );
}

#[test]
fn a_vote_requires_five_distinct_paths() {
    let paths = ["附件里", "福建里", "附建里", "附健里", "附箭里"];
    assert_eq!(agreement(paths.into_iter()), 4);
    assert_eq!(agreement(paths.into_iter().take(4)), 0);
    assert_eq!(agreement(["附件里"; PAGE].into_iter()), 0);
}

#[test]
fn a_tied_beam_preserves_the_closer_fifth_choice() {
    let mut choices = ["首选", "次选", "三选", "四选", "五选", "备份"]
        .map(|v| Choice::new(v.into(), Mode::Full))
        .to_vec();
    merge_paths(&mut choices, "", &["四选", "备份"], 0., false);
    assert_eq!(choices[4].text, "五选");
}

#[test]
fn a_short_reserve_shares_the_first_page_with_a_prefix() {
    let mode = Mode::Full;
    let mut reading = Reading {
        mode,
        n: 14,
        complete: true,
        hint: "xian zai you kong".into(),
        choices: ["现在有孔", "现在有控", "现在又空", "现在", "现"]
            .map(|s| Choice::native(s.into(), mode, super::Span::Native(0)))
            .to_vec(),
    };
    let offer = |s: &str| Review {
        reserve: Some(s.into()),
        ..Review::default()
    };
    offer("现在又空").supplement(&mut reading);
    assert_eq!(reading.choices.len(), PAGE);
    offer("现在有空").supplement(&mut reading);
    assert_eq!(reading.choices[3].text, "现在");
    assert_eq!(reading.choices[4].text, "现在有空");
    assert_eq!(reading.choices[5].text, "现");
    reading.choices.remove(3);
    offer("现在又控").supplement(&mut reading);
    assert_eq!(reading.choices.len(), PAGE);
}
