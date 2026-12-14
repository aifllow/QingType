use super::{Proposal, terms};
use serde::Deserialize;
use std::sync::LazyLock;

const MAX: usize = 32;
type Layer<const I: usize, const O: usize> = ([[f32; I]; O], [f32; O]);

#[derive(Deserialize)]
struct Transformer {
    proj: Layer<24, 8>,
    qkv: Layer<8, 24>,
    out: Layer<8, 8>,
    ff: Layer<8, 8>,
    head: Layer<8, 1>,
}

static NET: LazyLock<Transformer> =
    LazyLock::new(|| serde_json::from_str(include_str!("../../../assets/recovery.json")).unwrap());

fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

fn linear<const I: usize, const O: usize>((w, b): &Layer<I, O>, x: &[f32; I]) -> [f32; O] {
    std::array::from_fn(|i| dot(&w[i], x) + b[i])
}

fn softmax(scores: &mut [f32]) {
    let max = scores.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let mut sum = 0.;
    for x in &mut *scores {
        *x = (*x - max).exp();
        sum += *x;
    }
    for x in scores {
        *x /= sum;
    }
}

fn features(raw: &str, proposal: &Proposal) -> [f32; 24] {
    let word = proposal.name.to_ascii_lowercase();
    let (a, b) = (raw.len(), word.len());
    let norm = a.max(b) as f32;
    let suffix = raw
        .bytes()
        .rev()
        .zip(word.bytes().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let mut row = [0; MAX + 1];
    for x in raw.bytes() {
        let mut prev = 0;
        for (j, y) in word.bytes().enumerate() {
            let next = if x == y {
                prev + 1
            } else {
                row[j].max(row[j + 1])
            };
            prev = std::mem::replace(&mut row[j + 1], next);
        }
    }
    let mut f = [0.; 24];
    f[..18].copy_from_slice(&proposal.features);
    f[18..].copy_from_slice(&[
        a as f32 / 10.,
        b as f32 / 10.,
        suffix as f32 / norm,
        row[b] as f32 / norm,
        (row[b] == a.min(b)) as u8 as f32,
        (a.abs_diff(b) == 1) as u8 as f32,
    ]);
    f
}

impl Transformer {
    fn predict(&self, raw: &str, choices: &[Proposal]) -> (usize, f32) {
        // 第一个位置始终表示保留原词。
        let tokens = std::iter::once([0.; 24])
            .chain(choices.iter().map(|p| features(raw, p)))
            .map(|x| {
                let h = linear(&self.proj, &x);
                (h, linear(&self.qkv, &h))
            })
            .collect::<Vec<_>>();
        let scores = &mut [0.; MAX + 1][..tokens.len()];
        let weights = &mut [0.; MAX + 1][..tokens.len()];
        for (score, (h, q)) in scores.iter_mut().zip(&tokens) {
            for (w, (_, k)) in weights.iter_mut().zip(&tokens) {
                *w = dot(&q[..8], &k[8..16]) / 8f32.sqrt();
            }
            softmax(weights);
            let context = std::array::from_fn(|i| {
                tokens
                    .iter()
                    .zip(&*weights)
                    .map(|((_, v), w)| w * v[16 + i])
                    .sum()
            });
            let mut hidden = linear(&self.out, &context);
            for (y, residual) in hidden.iter_mut().zip(h) {
                *y += residual;
            }
            for (x, y) in linear(&self.ff, &hidden).into_iter().zip(&mut hidden) {
                *y += x / (1. + (-x).exp());
            }
            *score = linear(&self.head, &hidden)[0];
        }
        softmax(scores);
        scores
            .iter()
            .copied()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap()
    }
}

fn ambiguous(raw: &str, word: &str) -> bool {
    let mut other = false;
    super::letter_edits(raw, |s| {
        other |= s.len() > raw.len() && s != word && terms::established(s);
    });
    other
}

pub(super) fn competing_edit(dict: &super::Lexicon, raw: &str) -> bool {
    let n = raw.len();
    let known = |s: &str| terms::established(s) || dict.lookup(s).is_some();
    let mut near = String::with_capacity(n);
    for (i, c) in raw.char_indices() {
        near.clear();
        near.push_str(&raw[..i]);
        near.push_str(&raw[i + 1..]);
        if known(&near) {
            return true;
        }
        if i + 1 < n {
            near.insert(i + 1, c);
            if known(&near) {
                return true;
            }
        }
    }
    false
}

// Two interior letters can be dropped in both passes. A nearer spelling vetoes the repair.
pub(super) fn interior<'a>(
    dict: &'a super::Lexicon,
    raw: &str,
    protected: &[&str],
) -> Option<&'a str> {
    let n = raw.len();
    if !(7..=16).contains(&n)
        || !raw.bytes().all(|b| b.is_ascii_lowercase())
        || terms::ENGLISH.acronyms.contains(raw)
        || terms::protected_english(raw, protected)
    {
        return None;
    }
    let eng = &terms::ENGLISH;
    let mut matches = eng
        .words
        .with_prefix(&raw[..2])
        .chain(eng.names.with_prefix(&raw[..2]))
        .filter(|w| {
            if w.len() != n + 2 || !w.ends_with(&raw[n - 2..]) {
                return false;
            }
            let i = raw
                .bytes()
                .zip(w.bytes())
                .take_while(|(a, b)| a == b)
                .count()
                .min(n - 2);
            raw[i..] == w[i + 2..]
        });
    let full = matches.next()?;
    let (word, weight) = dict.lookup(full)?;
    if matches.any(|w| w != full)
        || competing_edit(dict, raw)
        || weight < 100
        || word != full
        || !eng.words.contains(full)
        || eng.names.contains(full)
        || eng.acronyms.contains(full)
        || dict.canonical(full).is_some()
        || terms::protected_english(full, protected)
    {
        return None;
    }
    let known = |s: &str| terms::established(s) || dict.lookup(s).is_some();
    let mut ambiguous = false;
    super::letter_edits(raw, |s| ambiguous = ambiguous || known(s));
    (!ambiguous).then_some(word)
}

pub(super) fn restore(raw: &str, choice: Proposal) -> Option<String> {
    let (index, p) = NET.predict(raw, std::slice::from_ref(&choice));
    (index == 1 && p >= 0.70).then_some(choice.name)
}

fn guarded(w: &str, reserved: &[&str]) -> bool {
    terms::protected_english(w, reserved)
        || matches!(w, "nothing" | "nobody" | "nowhere" | "neither" | "nor")
        || terms::ENGLISH.acronyms.contains(w)
        || terms::ENGLISH.names.contains(w)
}

pub(super) fn aligned(
    raw: &str,
    arcs: [&str; 2],
    reserved: &[&str],
    heard: &[String],
    proposal: impl Fn(&str, usize) -> Proposal,
) -> Option<String> {
    if guarded(raw, reserved)
        || !(4..=24).contains(&raw.len())
        || !raw.bytes().all(|c| c.is_ascii_lowercase())
    {
        return None;
    }
    let disputed = arcs[0] != arcs[1];
    let count = 1 + usize::from(disputed && !arcs.contains(&raw));
    let mut choices = Vec::with_capacity(count);
    for (i, &word) in arcs.iter().enumerate() {
        if raw == word || arcs[..i].contains(&word) {
            continue;
        }
        if disputed && word.starts_with(raw)
            || guarded(word, reserved)
            || !terms::ENGLISH.words.contains(word)
            || heard.iter().any(|w| w == word)
            || word.len() > 24
            || raw.len().abs_diff(word.len()) > 4
        {
            return None;
        }
        let option = proposal(word, count);
        if option.name != word {
            return None;
        }
        let f = features(raw, &option);
        let corroborated = f[9] == 1.
            && f[10] == 1.
            && f[22] == 1.
            && f[21] >= 0.5
            && word.starts_with(&raw[..1])
            && word.ends_with(&raw[raw.len() - 2..]);
        if !corroborated && (disputed && arcs.contains(&raw) && raw.len() < 6 || f[21] < 0.70) {
            return None;
        }
        choices.push(option);
    }
    if choices.is_empty() {
        return None;
    }
    let (i, p) = NET.predict(raw, &choices);
    (p >= 0.70).then_some(())?;
    Some(choices.swap_remove(i.checked_sub(1)?).name)
}

// In a mixed sentence, a repeated fragment can make the best spelling shorter.
fn fragmented(raw: &str, choice: &Proposal, p: f32) -> bool {
    let word = choice.name.as_str();
    let (a, b) = (raw.len(), word.len());
    if guarded(word, &[]) {
        return false;
    }
    if let Some(tail) = raw.strip_prefix(word) {
        return b >= 6
            && (3..b).contains(&tail.len())
            && word[1..].contains(tail)
            && !terms::established(tail)
            && terms::known(tail).is_none()
            && !guarded(tail, &[]);
    }
    if p < 0.75
        || b <= a
        || b > 2 * a
        || word.starts_with(raw)
        || !word.ends_with(&raw[a - 2..])
        || features(raw, choice)[22] != 1.
    {
        return false;
    }
    let x = &choice.features;
    let local = x[9] == 1. && x[11] == 1. && word.ends_with(&raw[1..]);
    let strong = p >= 0.80
        && b == a + 1
        && x[3] == 1.
        && word.starts_with(&raw[..2])
        && !ambiguous(raw, word);
    strong || (local || x[10] == 1.) && word.starts_with(&raw[..1])
}

pub(super) fn choose(
    raw: &str,
    choices: &[Proposal],
    mixed: bool,
    donor: impl FnOnce(&str) -> bool,
) -> Option<usize> {
    let a = raw.len();
    if !(5..=24).contains(&a)
        || !mixed && a < 6
        || !raw.bytes().all(|c| c.is_ascii_lowercase())
        || !(1..=MAX).contains(&choices.len())
        || choices.iter().any(|c| c.name.len() > MAX)
        || !mixed && !choices.iter().any(|c| c.name.len() > a)
        || terms::protected_english(raw, &[])
        || terms::ENGLISH.acronyms.contains(raw)
    {
        return None;
    }
    let (index, p) = NET.predict(raw, choices);
    let winner = index.checked_sub(1)?;
    let choice = choices.get(winner)?;
    let word = choice.name.as_str();
    let b = word.len();
    if p < 0.70 || !terms::ENGLISH.words.contains(word) || terms::protected_english(word, &[]) {
        return None;
    }

    if mixed && fragmented(raw, choice, p) {
        return Some(winner);
    }
    if a < 6 || b <= a || !word.starts_with(&raw[..2]) {
        return None;
    }
    let x = &choice.features;
    let single =
        b == a + 1 && x[3] == 1. && (x[8..11].contains(&1.) || x[11..14].iter().sum::<f32>() >= 2.);
    let confirmed = b > a + 1 && p >= 0.90 && x[10] == 1. && features(raw, choice)[22] == 1.;
    let local = b == a + 1 && x[3] == 1. && !terms::ENGLISH.names.contains(word) && donor(word);
    ((local || (single || confirmed) && word.ends_with(&raw[a - 2..])) && !ambiguous(raw, word))
        .then_some(winner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn several_valid_completions_require_abstention() {
        if terms::established("working") && terms::established("wording") {
            assert!(ambiguous("woring", "working"));
            assert!(ambiguous("woring", "wording"));
        }
    }

    #[test]
    fn keep_competes_with_all_spellings() {
        let mut choices = vec![];
        for (word, weight, prefix) in [
            ("int", 146, 3.),
            ("Intel", 158, 4.),
            ("inter", 123, 5.),
            ("internship", 112, 5.),
        ] {
            let n = word.len() as f32;
            let mut f = [0.; 18];
            f[0] = 1.;
            f[3] = (n == 10.) as u8 as f32;
            f[4] = prefix / n.max(9.);
            f[5] = (n - 9.).abs() / n.max(9.);
            f[6] = (word == "int" || word == "inter") as u8 as f32;
            f[10] = (word == "Intel") as u8 as f32;
            f[11..13].fill(1.);
            f[14] = weight as f32 / 255.;
            f[15] = 0.25;
            f[16] = (word != "int") as u8 as f32;
            choices.push(Proposal {
                name: word.into(),
                features: f,
            });
        }
        let (winner, p) = NET.predict("intership", &choices);
        assert_eq!(winner, 4);
        assert!((p - 0.7228932).abs() < 1e-5, "{p}");
        if terms::ENGLISH.words.contains("internship") {
            assert_eq!(choose("intership", &choices, false, |_| false), Some(3));
        }
        choices.reverse();
        assert_eq!(NET.predict("intership", &choices).0, 1);
        assert_eq!(choose("Intership", &choices, false, |_| false), None);
        assert_eq!(choose("internshipship", &choices, false, |_| false), None);
        assert_eq!(
            choose(
                "intership",
                &vec![choices[0].clone(); MAX + 1],
                false,
                |_| false
            ),
            None
        );
    }
}
