use super::{BufRead, BufReader, Counts, File, Instant, LazyLock, Path, Result, Write, io};
use qingyan::text::{protected_english, sensitive};
use regex::Regex;
use similar::{Algorithm, DiffTag, capture_diff_slices, get_diff_ratio};

const NEGATIONS: &[&str] = &["nothing", "nobody", "nowhere", "neither", "nor"];

type Pick = (String, u32, u32, f32);
type Trace = (
    String,
    Vec<Pick>,
    serde::de::IgnoredAny,
    serde::de::IgnoredAny,
);

fn read(stream: &mut impl BufRead, id: &str) -> Result<Vec<Pick>> {
    let mut line = String::new();
    stream.read_line(&mut line)?;
    let (key, picks, _, _): Trace = serde_json::from_str(&line)?;
    if id.is_empty()
        || key != id
        || picks.len() > 192
        || picks
            .iter()
            .any(|(word, l, r, p)| word.is_empty() || l > r || !(0.0..=1.0).contains(p))
        || picks.windows(2).any(|w| w[0].2 >= w[1].1)
    {
        return Err("词路径编号、帧区间或分数无效".into());
    }
    Ok(picks)
}

fn slot<'a>(path: &'a [Pick], left: Option<&str>, right: Option<&str>) -> Option<&'a [Pick]> {
    let word = |i| path.get(i).map(|p: &Pick| p.0.as_str());
    let mut found = None;
    for start in 0..path.len() {
        if start.checked_sub(1).and_then(word) != left {
            continue;
        }
        for end in start + 1..=path.len().min(start + 2) {
            if word(end) == right && found.replace(&path[start..end]).is_some() {
                return None;
            }
        }
    }
    found
}

fn gaps<'a>(tokens: &[&str], path: &'a [Pick]) -> Vec<Option<&'a [Pick]>> {
    let labels: Vec<_> = path.iter().map(|p| p.0.as_str()).collect();
    let mut gaps = vec![None; tokens.len()];
    for op in capture_diff_slices(Algorithm::Myers, tokens, &labels) {
        let (tag, text, audio) = op.as_tag_tuple();
        if tag == DiffTag::Replace && text.len() == 1 && audio.len() == 1 {
            gaps[text.start] = Some(&path[audio]);
        }
    }
    gaps
}

fn proposal(a: &[Pick], b: &[Pick], counts: &Counts) -> Option<(f32, String)> {
    if a.len() != b.len() {
        return None;
    }
    let mut confidence: f32 = 1.;
    let mut words = vec![];
    for ((word, l, r, p), (other, u, v, q)) in a.iter().zip(b) {
        if (word, l, r) != (other, u, v)
            || !(2..=32).contains(&word.len())
            || !word.bytes().all(|b| b.is_ascii_lowercase())
            || !counts.lower.contains(word)
            || protected_english(word, NEGATIONS)
            || words.contains(&word.as_str())
        {
            return None;
        }
        confidence = confidence.min(*p).min(*q);
        words.push(word.as_str());
    }
    Some((confidence, words.join(" ")))
}

fn reconcile(text: &mut String, tracks: [&[Pick]; 2], counts: &Counts, align: bool) -> bool {
    static UNITS: LazyLock<Regex> = LazyLock::new(|| Regex::new("[㐀-鿿0-9]|[a-zA-Z]+").unwrap());
    if text.len() > 2048
        || text.contains(['@', '/', '`', '_', '#', '+', '-', '.', '\\', '\''])
        || text.contains(['「', '」', '“', '”', '‘', '’', '『', '』', '"'])
        || sensitive(text)
    {
        return false;
    }
    let tokens: Vec<_> = UNITS.find_iter(text).collect();
    let word = |i| tokens.get(i).map(|m: &regex::Match| m.as_str());
    let choose = |global: bool| {
        let aligned = global.then(|| {
            let labels: Vec<_> = tokens.iter().map(|m| m.as_str()).collect();
            tracks.map(|path| gaps(&labels, path))
        });
        let mut best = None;
        for (i, token) in tokens.iter().enumerate() {
            let old = token.as_str();
            if !(3..=32).contains(&old.len())
                || !old.bytes().all(|b| b.is_ascii_lowercase())
                || protected_english(old, NEGATIONS)
                || counts.dictionary.contains(old)
                || counts.terms.contains(old)
                || tokens
                    .iter()
                    .filter(|m| m.as_str().eq_ignore_ascii_case(old))
                    .count()
                    != 1
            {
                continue;
            }
            let left = i.checked_sub(1).and_then(word);
            let right = word(i + 1);
            if [left, right].into_iter().flatten().any(|w| {
                w.as_bytes()[0].is_ascii_digit()
                    || matches!(w, "不" | "没" | "别" | "无" | "未" | "勿")
            }) {
                continue;
            }
            if left.is_some()
                && right.is_some()
                && tokens
                    .windows(3)
                    .filter(|t| Some(t[0].as_str()) == left && Some(t[2].as_str()) == right)
                    .count()
                    != 1
            {
                continue;
            }
            let pair = match &aligned {
                Some([a, b]) => [a[i], b[i]],
                None => tracks.map(|t| slot(t, left, right)),
            };
            let [Some(a), Some(b)] = pair else {
                continue;
            };
            let Some((confidence, new)) = proposal(a, b, counts) else {
                continue;
            };
            let diff = capture_diff_slices(Algorithm::Myers, old.as_bytes(), new.as_bytes());
            let (floor, similarity) = if global { (0.40, 0.45) } else { (0.55, 0.50) };
            if confidence >= floor
                && get_diff_ratio(&diff, old.len(), new.len()) >= similarity
                && best
                    .as_ref()
                    .is_none_or(|(score, _, _)| confidence > *score)
            {
                best = Some((confidence, token.range(), new));
            }
        }
        best
    };
    if let Some((_, range, new)) = choose(false).or_else(|| if align { choose(true) } else { None })
    {
        text.replace_range(range, &new);
        return true;
    }
    false
}

fn cascade(
    text: &mut String,
    a: &[Pick],
    b: &[Pick],
    learned: Option<&[Pick]>,
    counts: &Counts,
    align: bool,
) {
    if !reconcile(text, [a, b], counts, align)
        && let Some(c) = learned
    {
        reconcile(text, [b, c], counts, true);
    }
}

pub(crate) fn run(words: &Path, frames: &Path, learned: Option<&Path>, align: bool) -> Result<()> {
    let counts = Counts::load(Path::new("-"), false)?;
    let mut words = BufReader::new(File::open(words)?);
    let mut frames = BufReader::new(File::open(frames)?);
    let mut learned = learned.map(File::open).transpose()?.map(BufReader::new);
    let mut out = io::BufWriter::new(io::stdout().lock());
    let mut times = vec![];
    for line in io::stdin().lock().lines() {
        let (id, mut text): (String, String) = serde_json::from_str(&line?)?;
        let a = read(&mut words, &id)?;
        let b = read(&mut frames, &id)?;
        let c = learned.as_mut().map(|f| read(f, &id)).transpose()?;
        let start = Instant::now();
        cascade(&mut text, &a, &b, c.as_deref(), &counts, align);
        times.push(start.elapsed().as_micros());
        serde_json::to_writer(&mut out, &(id, text))?;
        writeln!(out)?;
    }
    for input in [&mut words, &mut frames]
        .into_iter()
        .chain(learned.as_mut())
    {
        if !input.fill_buf()?.is_empty() {
            return Err("路径条数与成稿不一致".into());
        }
    }
    super::super::timing(times);
    Ok(out.flush()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn picks(s: &str) -> Vec<Pick> {
        s.split_whitespace()
            .enumerate()
            .map(|(i, w)| (w.to_owned(), i as u32, i as u32, 0.8))
            .collect()
    }
    #[test]
    fn a_second_vote_can_fill_a_gap_but_cannot_replace_the_first_edit() {
        let mut counts = Counts::default();
        counts.lower.extend(["meeting".into(), "review".into()]);
        let draft = "去 meing 吧 再 revie 一 次";
        let cross = picks("去 meeting 吧 再 revie 一 次");
        let old = picks("去 meeting 吧 再 review 一 次");
        let new = picks("去 meing 吧 再 review 一 次");
        let mut text = draft.to_owned();
        cascade(&mut text, &[], &old, Some(&new), &counts, true);
        assert_eq!(text, "去 meing 吧 再 review 一 次");
        cascade(&mut text, &cross, &old, Some(&new), &counts, true);
        assert_eq!(text, "去 meeting 吧 再 review 一 次");
        let mut text = draft.to_owned();
        cascade(&mut text, &cross, &old, Some(&new), &counts, true);
        assert_eq!(text, "去 meeting 吧 再 revie 一 次");
    }

    #[test]
    fn alignment_requires_unique_anchors_and_the_same_frames() {
        let mut counts = Counts::default();
        counts.lower.insert("meeting".into());
        counts.dictionary.insert("meet".into());
        counts.terms.insert("mting".into());
        let a = picks("去 meeting 吧");
        let scored = |s: &str, b: &[Pick]| {
            let mut t = s.to_owned();
            reconcile(&mut t, [&a, b], &counts, false);
            t
        };
        let input = "去 meing 吧。";
        assert_eq!(scored(input, &a), "去 meeting 吧。");
        for s in [
            "去 meet 吧。",
            "去 mting 吧。",
            "去 Meing 吧。",
            "去 meing_1 吧。",
            "去 xyz 吧。",
            "去 `meing` 吧。",
            "去 meing 吗。",
        ] {
            assert_eq!(scored(s, &a), s);
        }
        let mut low = a.clone();
        low[1].3 = 0.54;
        for b in [
            low,
            picks("去 morning 吧"),
            picks("我 去 meeting 吧"),
            picks("去 meeting 吧 去 meeting 吧"),
        ] {
            assert_eq!(scored(input, &b), input);
        }
    }
    #[test]
    fn a_fused_word_can_split_without_touching_numbers_or_negations() {
        let mut counts = Counts::default();
        counts
            .lower
            .extend(["fully", "functional", "not"].map(String::from));
        let input = "都 fullyfunctional 了。";
        let mut text = input.to_owned();
        let good = picks("都 fully functional 了");
        reconcile(&mut text, [&good, &good], &counts, false);
        assert_eq!(text, "都 fully functional 了。");
        for (src, path) in [
            ("都 notfunctional 了。", "都 not functional 了"),
            (input, "都 fully fully 了"),
            ("3fullyfunctional", "3 fully functional"),
            ("不 fullyfunctional", "不 fully functional"),
            ("都 fullyfunctional 了都 完 了。", "都 fully functional 了"),
        ] {
            let mut t = src.to_owned();
            let candidates = picks(path);
            reconcile(&mut t, [&candidates, &candidates], &counts, false);
            assert_eq!(t, src);
        }
    }

    #[test]
    fn matching_spans_survive_repeated_context_but_never_consume_adjacent_hanzi() {
        let tokens = ["去", "meing", "吧", "去", "上", "班", "吧"];
        let path = picks("去 meeting 吧 去 上 班 吧");
        let split = picks("去 meet them 吧 去 上 班 吧");
        assert!(gaps(&tokens, &split)[1].is_none());
        assert_eq!(gaps(&tokens, &path)[1], Some(&path[1..2]));
        assert!(gaps(&tokens, &picks("去 meeting 吗 去 上 班 吧"))[1].is_none());
        let mut counts = Counts::default();
        counts.lower.insert("meeting".into());
        let input = "去 meing 吧去上班吧。";
        let mut text = input.to_string();
        reconcile(&mut text, [&path, &path], &counts, true);
        assert_eq!(text, "去 meeting 吧去上班吧。");
        for bad in [
            picks("去 meet 吧 去 上 班 吧"),
            picks("去 meeting 吗 去 上 班 吧"),
        ] {
            let mut text = input.to_string();
            reconcile(&mut text, [&path, &bad], &counts, true);
            assert_eq!(text, input);
        }
    }

    #[test]
    fn fallback_cannot_displace_an_accepted_word_or_insert_a_negation() {
        let mut counts = Counts::default();
        counts
            .lower
            .extend(["maybe", "meeting", "nobody"].map(String::from));
        let mut path = picks("去 meeting 吧 maybe 了");
        path[1].3 = 0.46;
        let mut text = "去 meing 吧 mabe 了".to_owned();
        reconcile(&mut text, [&path, &path], &counts, true);
        assert_eq!(text, "去 meing 吧 maybe 了");
        let mut text = "去 meing 吧".to_owned();
        reconcile(&mut text, [&path[..3], &path[..3]], &counts, true);
        assert_eq!(text, "去 meeting 吧");
        path[1].0 = "nobody".into();
        let mut text = "去 nobdy 吧".to_owned();
        reconcile(&mut text, [&path[..3], &path[..3]], &counts, true);
        assert_eq!(text, "去 nobdy 吧");
    }

    #[test]
    fn reject_unmatched_ids_inverted_frames_and_invalid_probabilities() {
        for s in [
            r#"["2",[],1,[]]"#,
            r#"["1",[["a",4,3,0.9]],1,[]]"#,
            r#"["1",[["a",1,3,1.1]],1,[]]"#,
            r#"["1",[["a",1,3,0.9],["b",3,4,0.2]],1,[]]"#,
        ] {
            assert!(read(&mut s.as_bytes(), "1").is_err());
        }
    }
}
