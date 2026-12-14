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
    PHRASES
        .iter()
        .any(|w| primary.contains(w) && !first.contains(w))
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

impl Sentences {
    pub fn prepare(&mut self, keys: &str, mode: Mode, hint: &str) {
        match hint.split_whitespace().take(WINDOW + 1).count() {
            4..=WINDOW if mode == Mode::Full && !keys.is_empty() => self.prefetch(keys),
            4.. => self.prefetch(&window(hint)),
            _ => (),
        }
    }

    pub fn extend(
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
            if pos == PAGE && (n > WINDOW || next_page.len() == 3) {
                break;
            }
        }
        if let (Some((model, decoder)), Some(index)) = (uer, review) {
            model.review(choices, index, Some(self.margin), hint, decoder);
        }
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
    }

    pub fn combine(&mut self, raw: &str, r: &mut Reading, neural: bool) -> (bool, Option<f32>) {
        let n = r.hint.split_whitespace().count();
        if !(4..=12).contains(&n) || r.choices[0].text.chars().count() != n {
            return (false, None);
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
            lines.push((text, alternate));
            if n == 4 {
                break;
            }
        }
        let Some(&(first, alternate)) = lines.first() else {
            return (false, None);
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
        (agreed && n > 4, lead.filter(|_| !alternate))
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
