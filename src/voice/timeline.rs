use crate::text::{lexicon, rx, sensitive, terms};
use serde::{Deserialize, Serialize};

#[derive(Default, Deserialize, Serialize)]
pub(super) struct Track(Vec<Stamp>);

// First and last token emissions in milliseconds, relative to the same PCM segment.
#[derive(Deserialize, Serialize, PartialEq)]
struct Stamp(String, i32, i32);

fn units(text: &str) -> impl Iterator<Item = regex::Match<'_>> {
    rx!(r"[A-Za-z]+|[\p{Han}\d]").find_iter(text)
}

impl Track {
    pub(super) fn new(tokens: &[String], times: &[f32], origin: f32) -> Option<Self> {
        if tokens.is_empty()
            || tokens.len() != times.len()
            || !origin.is_finite()
            || !times.is_sorted()
            || !times.iter().all(|t| (0.0..=60.0).contains(t))
        {
            return None;
        }
        let mut text = String::new();
        let mut clock = Vec::new();
        for (piece, t) in tokens.iter().zip(times) {
            text.push_str(piece);
            clock.resize(text.len(), ((t + origin) * 1000.).round() as i32);
        }
        Some(Self(
            units(&text)
                .map(|w| {
                    Stamp(
                        w.as_str().to_ascii_lowercase(),
                        clock[w.start()],
                        clock[w.end() - 1],
                    )
                })
                .collect(),
        ))
    }

    fn at(&self, ms: i32, tolerance: u32) -> Option<&Stamp> {
        let mut near = self.0.iter().filter(|s| s.1.abs_diff(ms) <= tolerance);
        let only = near.next()?;
        near.next().is_none().then_some(only)
    }

    fn between(&self, left: &Stamp, right: &Stamp, lag: i32) -> Option<&Stamp> {
        let anchor =
            |a: &Stamp, b: &Stamp| a.0 == b.0 && a.1.abs_diff(b.1.saturating_add(lag)) <= 120;
        let mut hits = self
            .0
            .windows(3)
            .filter(|w| anchor(&w[0], left) && anchor(&w[2], right));
        let [a, mid, b] = hits.next()? else {
            return None;
        };
        (hits.next().is_none()
            && mid.1.saturating_sub(a.2) >= 120
            && b.1.saturating_sub(mid.2) >= 100)
            .then_some(mid)
    }
}

// Both decoders must agree on the letters and on the time occupied by the pair.
fn space(raw: &str, word: &Stamp, alt: &Track, live: &Track, reserved: &[&str]) -> Option<usize> {
    let split = raw.find(|c: char| c.is_ascii_uppercase())?;
    let (left, right) = raw.split_at(split);
    if !left.bytes().all(|c| c.is_ascii_lowercase())
        || !right.bytes().all(|c| c.is_ascii_uppercase())
        || !(right == "I" && terms::ENGLISH.words.contains(left)
            || (2..=5).contains(&right.len()) && matches!(left, "the" | "an" | "a"))
        || word.2.saturating_sub(word.1) < 120
        || terms::established(&word.0)
        || terms::ENGLISH.acronyms.contains(&word.0)
        || lexicon::current().canonical(&word.0).is_some()
        || [raw, left, right]
            .iter()
            .any(|s| terms::custom(s, reserved))
    {
        return None;
    }
    let confirms = |track: &Track, lag, tolerance| {
        let mut pairs = track.0.windows(2).filter(|p| {
            p[0].1.abs_diff(word.1.saturating_add(lag)) <= tolerance
                && p[1].2.abs_diff(word.2.saturating_add(lag)) <= tolerance
                && p[1].1.saturating_sub(p[0].2) >= 100
                && p[0].0 == left
                && p[1].0.eq_ignore_ascii_case(right)
        });
        pairs.next().is_some() && pairs.next().is_none()
    };
    (confirms(alt, 0, 60) || confirms(live, 300, 140)).then_some(split)
}

fn han(s: &Stamp) -> bool {
    rx!(r"^\p{Han}$").is_match(&s.0)
}

pub(super) fn rivals<'a>(tracks: &'a [Track], raw: &str) -> Option<[&'a str; 2]> {
    let [base, alt, live, ..] = tracks else {
        return None;
    };
    let mut occurrences = base.0.iter().filter(|s| s.0 == raw);
    let word = occurrences.next()?;
    if word.1 >= word.2 || occurrences.next().is_some() {
        return None;
    }
    let matching = |track: &'a Track, delay, tolerance| {
        let mut near = track.0.iter().filter(|s| {
            s.0.is_ascii()
                && s.1.abs_diff(word.1.saturating_add(delay)) <= tolerance
                && s.2.abs_diff(word.2.saturating_add(delay)) <= tolerance.max(180)
        });
        let one = near.next()?;
        near.next().is_none().then_some(one.0.as_str())
    };
    Some([matching(alt, 0, 120)?, matching(live, 280, 240)?])
}

fn clipped(old: &str, full: &str, heard: &str) -> bool {
    full.starts_with(old)
        && heard.starts_with(old)
        && (heard == full
            || (heard.len() + 1 == full.len()
                && heard.is_ascii()
                && !terms::established(heard)
                && (old.len()..full.len()).any(|i| {
                    full.as_bytes()[i - 1] == full.as_bytes()[i]
                        && full[..i] == heard[..i]
                        && full[i + 1..] == heard[i..]
                })))
}

// The streaming decoder may carry a syllable dropped or repeated by both CTC passes.
fn syllable_gap(raw: &str, full: &str) -> bool {
    if let Some(repeat) = raw.strip_prefix(full) {
        return !repeat.is_empty() && repeat.len() < full.len() && full.ends_with(repeat);
    }
    let Some(gap @ 1..=3) = full.len().checked_sub(raw.len()) else {
        return false;
    };
    (gap == 1 && full.ends_with(raw))
        || (2..=raw.len() - 2).any(|i| raw[..i] == full[..i] && raw[i..] == full[i + gap..])
}

fn expand<'a>(base: &Track, i: usize, alt: &Track, live: &'a Track) -> Option<&'a str> {
    let old = &base.0[i];
    let a = alt.at(old.1, 60)?;
    // Zipformer emits words later than the offline CTC decoder.
    let l = live.at(old.1.saturating_add(280), 180)?;
    let w = &l.0;
    let raw = &old.0;
    if w == raw
        || (raw.len() > 16 && w.len() > 16)
        || !w.bytes().all(|b| b.is_ascii_lowercase())
        || l.2.abs_diff(a.2.saturating_add(340)) > 220
        || !terms::ENGLISH.words.contains(w)
        || terms::ENGLISH.names.contains(w)
    {
        return None;
    }
    if old.2 > old.1
        && old.2.abs_diff(a.2) <= 60
        && (a.0 == *raw || a.0 == *w)
        && !matches!(
            w.as_str(),
            "nothing" | "nobody" | "nowhere" | "neither" | "nor"
        )
        && syllable_gap(raw, w)
        && !terms::established(raw)
        && lexicon::current().lookup(raw).is_none()
    {
        return Some(w);
    }
    let gap @ 2..=5 = w.len().checked_sub(raw.len())? else {
        return None;
    };
    if a.2.saturating_sub(old.2) >= 180
        && clipped(raw, w, &a.0)
        && base
            .0
            .get(i + 1)
            .is_none_or(|next| a.2 < next.1 && !w.ends_with(&next.0))
    {
        return Some(w);
    }
    let left = base.0.get(i.checked_sub(1)?)?;
    let right = base.0.get(i + 1)?;
    (a.0 == *w
        && old.1 < old.2
        && old.2.abs_diff(a.2) <= 60
        && han(left)
        && han(right)
        && alt.between(left, right, 0) == Some(a)
        && live.between(left, right, 180) == Some(l)
        && (1..=raw.len() - 2).any(|j| raw[..j] == w[..j] && raw[j..] == w[j + gap..]))
    .then_some(w)
}

// CTC may emit a piece twice even when the streaming decoder misses the word.
fn collapse(old: &Stamp, alt: &Track) -> Option<&'static str> {
    let raw = old.0.as_str();
    if raw.len() < 6
        || old.2 <= old.1
        || terms::established(raw)
        || lexicon::current().lookup(raw).is_some()
    {
        return None;
    }
    let second = alt.at(old.1, 60)?;
    if second.2.abs_diff(old.2) > 120 {
        return None;
    }
    let mut found = None;
    for n in 2..=10.min(raw.len() / 2) {
        for j in n..=raw.len() - n {
            let (left, right) = raw.split_at(j);
            if !left.ends_with(&right[..n]) {
                continue;
            }
            let reduced = format!("{left}{}", &right[n..]);
            let Some(word) = terms::ENGLISH.words.stored_key(&reduced) else {
                continue;
            };
            if word.len() < 4
                || terms::ENGLISH.names.contains(word)
                || matches!(word, "nothing" | "nobody" | "nowhere" | "neither")
                || (second.0 != word && second.0 != raw)
                || word.len() == n
                || (second.0 != word && n == 2 && word.len() < 8)
                || found.is_some_and(|prev| prev != word)
            {
                return None;
            }
            found = Some(word);
        }
    }
    found
}

fn missing(left: &Stamp, right: &Stamp, alt: &Track, live: &Track) -> Option<&'static str> {
    if right.1.saturating_sub(left.2) < 360
        || [left, right]
            .iter()
            .any(|s| !han(s) || "零〇一二两三四五六七八九十百千万亿幺不没别未无勿".contains(&s.0))
    {
        return None;
    }
    let a = alt.between(left, right, 0)?;
    let b = live.between(left, right, 180)?;
    let name = terms::known(&a.0)?;
    (a.0 == b.0
        && terms::brand(name)
        && a.1.abs_diff(b.1.saturating_sub(280)) <= 180
        && a.2.abs_diff(b.2.saturating_sub(340)) <= 220)
        .then_some(name)
}

pub(super) fn restore(text: &mut String, tracks: &[Track], reserved: &[&str]) {
    let [base, alt, live, ..] = tracks else {
        return;
    };
    if live.0.is_empty() || alt.0.is_empty() || sensitive(text) || super::punctuation::literal(text)
    {
        return;
    }
    let words: Vec<_> = units(text).collect();
    if words.len() != base.0.len()
        || !words
            .iter()
            .zip(&base.0)
            .all(|(m, w)| m.as_str().eq_ignore_ascii_case(&w.0))
    {
        return;
    }
    for (i, (m, word)) in words.iter().zip(&base.0).enumerate() {
        if i > 0
            && let Some(name) = missing(&base.0[i - 1], word, alt, live)
            && words[i - 1].end() == m.start()
            && !terms::custom(name, reserved)
            && !base.0.iter().any(|s| s.0.eq_ignore_ascii_case(name))
            && !reserved
                .iter()
                .any(|s| s.contains(&text[words[i - 1].start()..m.end()]))
        {
            let mut probe = text.clone();
            probe.insert(m.start(), ' ');
            if super::guard::protected(text, &probe) {
                probe.replace_range(m.start()..m.start() + 1, name);
                if let Some(token) = terms::english().find_at(&probe, m.start())
                    && !terms::literal(&probe, token)
                {
                    *text = probe;
                    return;
                }
            }
        }
        let raw = m.as_str();
        if let Some(split) = space(raw, word, alt, live, reserved)
            && !terms::literal(text, *m)
            && terms::english()
                .find_at(text, m.start())
                .is_some_and(|t| t.range() == m.range())
        {
            text.insert(m.start() + split, ' ');
            return;
        }
        if !(4..=24).contains(&m.len())
            || !raw.bytes().all(|b| b.is_ascii_alphabetic())
            || !raw[1..].bytes().all(|b| b.is_ascii_lowercase())
            || (raw != word.0 && m.start() != 0)
        {
            continue;
        }
        if let Some(new) = expand(base, i, alt, live).or_else(|| collapse(word, alt))
            && (raw == word.0 || raw.as_bytes()[0].eq_ignore_ascii_case(&new.as_bytes()[0]))
            && !terms::protected_english(&word.0, reserved)
            && !terms::protected_english(new, reserved)
            && !terms::literal(text, *m)
            && terms::english()
                .find_at(text, m.start())
                .is_some_and(|t| t.range() == m.range())
            && !terms::ENGLISH.names.contains(&word.0)
            && !terms::ENGLISH.acronyms.contains(&word.0)
            && !base.0.iter().any(|s| s.0 == new)
            && lexicon::current().canonical(&word.0).is_none()
            && lexicon::current().canonical(new).is_none_or(|n| n == new)
        {
            let keep = usize::from(raw != word.0);
            text.replace_range(m.start() + keep..m.end(), &new[keep..]);
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(s: &str, ms: &[u16]) -> Track {
        let tokens: Vec<_> = s.split('|').map(String::from).collect();
        let times: Vec<_> = ms.iter().map(|&t| f32::from(t) / 1000.).collect();
        Track::new(&tokens, &times, 0.).unwrap()
    }

    fn result(s: &str, tracks: &[Track], reserved: &[&str]) -> String {
        let mut text = s.to_owned();
        restore(&mut text, tracks, reserved);
        text
    }
    #[test]
    fn recover_spaces_only_at_confirmed_word_boundaries() {
        let heard = |s: &str, a: &str, b: &str| {
            [
                track(s, &[0, 120, 420, 720]),
                track(a, &[0, 120, 420, 720]),
                track(b, &[280, 400, 760, 1020]),
            ]
        };
        let alt = heard("说|just|I|走", "说|just| I|走", "说|just|I|走");
        assert_eq!(result("说 justI 走", &alt, &[]), "说 just I 走");
        assert_eq!(result("说 justI 走", &alt, &["justI"]), "说 justI 走");
        assert_eq!(result("说 justI 走", &alt, &["Just"]), "说 justI 走");
        assert_eq!(result("说 justI.io 走", &alt, &[]), "说 justI.io 走");
        assert_eq!(result("说 `justI` 走", &alt, &[]), "说 `justI` 走");
        let live = heard("说|whenever|I|走", "说|whenever|I|走", "说|WHENEVER| I|走");
        assert_eq!(result("说 wheneverI 走", &live, &[]), "说 whenever I 走");
        let mut late = live;
        late[2] = track("说|WHENEVER| I|走", &[200, 400, 1250, 1350]);
        assert_eq!(result("说 wheneverI 走", &late, &[]), "说 wheneverI 走");
        let short = heard("看|the|AI|吧", "看|the| AI|吧", "看|the| AI|吧");
        assert_eq!(result("看 theAI 吧", &short, &[]), "看 the AI 吧");
        let acronym = heard("看|a|MD|吧", "看|a| MD|吧", "看|a|MD|吧");
        assert_eq!(result("看 aMD 吧", &acronym, &[]), "看 aMD 吧");
        let brand = heard("看|Open|AI|吧", "看|Open| AI|吧", "看|Open| AI|吧");
        assert_eq!(result("看 OpenAI 吧", &brand, &[]), "看 OpenAI 吧");
    }

    #[test]
    fn rivals_need_a_unique_source_and_matching_start_and_end() {
        let mut tracks = [
            track("di|cus", &[500, 800]),
            track("dis|cus", &[500, 800]),
            track("DIS|CUSS", &[780, 1100]),
        ];
        assert_eq!(rivals(&tracks, "dicus"), Some(["discus", "discuss"]));
        assert_eq!(rivals(&tracks[..2], "dicus"), None);
        for bad in [
            track("dis|cuss", &[780, 1600]),
            track("dis|cuss", &[260, 950]),
            track("discuss| |discus", &[900, 910, 950]),
        ] {
            tracks[2] = bad;
            assert_eq!(rivals(&tracks, "dicus"), None);
        }
        tracks[2] = track("DIS|CUSS", &[780, 1100]);
        tracks[0] = track("di|cus| |dicus", &[500, 800, 850, 1400]);
        assert_eq!(rivals(&tracks, "dicus"), None);
    }

    #[test]
    fn resolves_repeated_pieces_inside_a_word_only_on_the_same_clock() {
        let entire = track("sorry|sorry", &[80, 200]);
        assert_eq!(collapse(&entire.0[0], &track("sorry", &[80])), None);
        let mut tracks = [
            track("room|om|mate", &[100, 220, 340]),
            track("room|om|mate", &[100, 220, 340]),
            track("的", &[350]),
        ];
        assert_eq!(result("roomommate", &tracks, &[]), "roommate");
        assert_eq!(
            result("roomommate", &tracks, &["my roomommate"]),
            "roomommate"
        );
        assert_eq!(result("roomommate.rs", &tracks, &[]), "roomommate.rs");
        tracks[1] = track("room|om|mate", &[100, 220, 700]);
        assert_eq!(result("roomommate", &tracks, &[]), "roomommate");
        for word in [
            "cocoa",
            "banana",
            "minining",
            "bookkeeper",
            "canalcanal",
            "islandisland",
        ] {
            let pieces = format!("{}|{}", &word[..3], &word[3..]);
            let t = track(&pieces, &[100, 250]);
            assert_eq!(collapse(&t.0[0], &t), None);
        }
    }

    #[test]
    fn aligns_subwords_to_unpadded_audio() {
        let tokens = ["用".into(), "gi".into(), "thub".into(), "。".into()];
        let stamps = Track::new(&tokens, &[1., 1.15, 1.39, 1.51], -1.).unwrap();
        assert!(stamps.0 == track("用|Git|Hub", &[0, 150, 390]).0);
        for bad in [&[0.][..], &[0., 1., 0., 2.], &[0., 1., 2., f32::NAN]] {
            assert!(Track::new(&tokens, bad, 0.).is_none());
        }
    }

    #[test]
    fn requires_both_matching_neighbors_and_the_same_clock() {
        let mut tracks = [
            track("用|ra|te|来", &[0, 300, 480, 1000]),
            track("用|re|late|来", &[0, 300, 480, 1000]),
            track("用|RE|LATE|来", &[180, 580, 820, 1180]),
        ];
        assert_eq!(result("用 rate 来", &tracks, &[]), "用 relate 来");
        assert_eq!(result("用 rate 来", &tracks[..2], &[]), "用 rate 来");
        for bad in [
            track("用|RE|LATE|了", &[180, 580, 820, 1180]),
            track("用|RE|LATE|来", &[780, 1180, 1420, 1780]),
            track("用|RA|TE|来", &[180, 580, 820, 1180]),
        ] {
            tracks[2] = bad;
            assert_eq!(result("用 rate 来", &tracks, &[]), "用 rate 来");
        }
    }

    #[test]
    fn reuses_aligned_subwords_only_for_unknown_spellings() {
        let aligned = |raw, full| {
            [
                track(raw, &[300, 480]),
                track(raw, &[300, 480]),
                track(full, &[580, 820]),
            ]
        };
        for (raw, full) in [
            ("fe|ing", "feel|ing"),
            ("vid|eoo", "vid|eo"),
            ("tu|dy", "stu|dy"),
            ("application|plication", "app|lication"),
        ] {
            let tracks = aligned(raw, full);
            let raw = raw.replace('|', "");
            let full = full.replace('|', "");
            assert_eq!(result(&raw, &tracks, &[]), full);
            assert_eq!(result(&raw, &tracks, &[&raw]), raw);
            assert_eq!(result(&raw, &tracks, &[&full]), raw);
        }
        let mut tracks = aligned("fe|ing", "feel|ing");
        assert_eq!(result("Feing", &tracks, &[]), "Feeling");
        tracks[1] = track("fe|ing", &[300, 660]);
        assert_eq!(result("feing", &tracks, &[]), "feing");
        assert_eq!(result("Tudy", &aligned("tu|dy", "stu|dy"), &[]), "Tudy");
        assert_eq!(result("plan", &aligned("pl|an", "pl|ain"), &[]), "plan");
        assert_eq!(
            result("othing", &aligned("ot|hing", "not|hing"), &[]),
            "othing"
        );
    }

    #[test]
    fn preserves_case_literals_and_user_words() {
        let tracks = [
            track("Swim", &[200]),
            track("Swim|ing", &[200, 520]),
            track("SWIM|MING", &[480, 860]),
        ];
        assert_eq!(result("Swim！", &tracks, &[]), "Swimming！");
        for text in [
            "SWIM",
            "SwIm",
            "“Swim”",
            "Swim+",
            "@Swim",
            "Swim.txt",
            "Swim2",
        ] {
            assert_eq!(result(text, &tracks, &[]), text);
        }
        for word in ["swim", "My Swimming"] {
            assert_eq!(result("Swim", &tracks, &[word]), "Swim");
        }
    }

    #[test]
    fn never_duplicates_the_following_token() {
        let tracks = [
            track("walk| way", &[200, 500]),
            track("walk|way", &[200, 520]),
            track("WALK|WAY", &[480, 860]),
        ];
        assert_eq!(result("walk way", &tracks, &[]), "walk way");
    }

    #[test]
    fn inserts_only_an_agreed_brand_inside_a_clear_gap() {
        let tracks = |a: &str, b: &str| {
            [
                track(&format!("{a}|{b}"), &[0, 1000]),
                track(&format!("{a}|git|hub|{b}"), &[0, 250, 580, 1000]),
                track(&format!("{a}|GIT|HUB|{b}"), &[180, 530, 900, 1180]),
            ]
        };
        let mut pair = tracks("在", "查");
        assert_eq!(result("在查", &pair, &[]), "在GitHub查");
        assert_eq!(result("在，查", &pair, &[]), "在，查");
        for word in ["GitHub", "在查"] {
            assert_eq!(result("在查", &pair, &[word]), "在查");
        }
        pair[2] = track("在|GIT|LAB|查", &[180, 530, 900, 1180]);
        assert_eq!(result("在查", &pair, &[]), "在查");
        for (a, b) in [("发", "送"), ("不", "查"), ("一", "天")] {
            let text = format!("{a}{b}");
            assert_eq!(result(&text, &tracks(a, b), &[]), text);
        }
    }
}
