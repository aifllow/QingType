use super::{
    Choice, PAGE, Span,
    attention::{Block, State, sites},
};
use std::sync::LazyLock;

static MODEL: LazyLock<Option<Block>> =
    LazyLock::new(|| serde_json::from_slice(include_bytes!("../../assets/contrast.json")).ok());

fn allowed(i: usize, pos: &[usize], old: f32, new: f32) -> bool {
    old <= 2. && new >= 4. && new - old >= 4. && isolated(i, pos)
}

fn isolated(i: usize, pos: &[usize]) -> bool {
    (i == 0 || pos[i - 1] + 1 != pos[i]) && pos.get(i + 1) != Some(&(pos[i] + 1))
}

pub(super) fn generate(
    base: &str,
    alt: &str,
    pos: &[usize],
    logits: &[f32],
    margin: f32,
) -> Option<String> {
    let (a, b) = logits.split_at(pos.len());
    let mut edits = (0..pos.len())
        .filter(|&i| allowed(i, pos, a[i], b[i]))
        .peekable();
    edits.peek()?;
    let net = MODEL.as_ref()?;
    let width = '字'.len_utf8();
    let rows = sites(base.len() / width, margin, pos, a, b);
    let mut state = State::default();
    let mut result = base.to_owned();
    for i in edits {
        let [keep, take] = rows[i].map(|row| net.cross(&[row], rows.as_flattened(), &mut state));
        let strong = a[i] <= 1. && take - keep >= 4. || b[i] >= 5. && take - keep >= 6.;
        if strong {
            let start = pos[i] * width;
            result.replace_range(start..start + width, &alt[start..start + width]);
        }
    }
    (base != result
        && super::preserves_markers(base, &result)
        && !super::sentence::drops_phrase(base, &result))
    .then_some(result)
}

pub(super) fn expand(
    choices: &mut Vec<Choice>,
    hint: &str,
    pos: &[usize],
    pair: &[f32],
    decoder: &mut super::Decoder,
    score: impl Fn(usize, char) -> Option<f32>,
) {
    let base = &choices[0].text;
    if hint.split_whitespace().count() != base.chars().count() {
        return;
    }
    let mut next = None;
    let mut novel = false;
    let mut certain = true;
    for (i, &j) in pos.iter().enumerate() {
        if !isolated(i, pos) || pair[i].min(pair[i + pos.len()]) > 2. {
            continue;
        }
        let Some(old) = base.chars().nth(j).and_then(|c| score(i, c)) else {
            continue;
        };
        if old > 2. {
            continue;
        }
        let Some(sound) = hint.split_whitespace().nth(j) else {
            continue;
        };
        let Some(syllable) = decoder.lookup(sound, super::Mode::Full, 36, true) else {
            continue;
        };
        if syllable.hint != sound {
            continue;
        }
        let mut best = ("", f32::NEG_INFINITY);
        let mut second = old;
        for c in &syllable.choices {
            if c.text.len() != 3 || !super::han(&c.text) || best.0 == c.text {
                continue;
            }
            let Some(v) = score(i, c.text.chars().next().unwrap()) else {
                continue;
            };
            if v > best.1 {
                second = second.max(best.1);
                best = (&c.text, v);
            } else {
                second = second.max(v);
            }
        }
        let prior = pair[i].max(pair[i + pos.len()]);
        if best.1 < prior {
            continue;
        }
        let extra = best.1 > prior;
        if extra {
            second = second.max(prior);
        }
        let floor = if extra { 7. } else { 5. };
        if best.1 >= floor && best.1 - second >= 3. {
            next.get_or_insert_with(|| base.clone())
                .replace_range(3 * j..3 * j + 3, best.0);
            novel |= extra;
            certain &= best.1 >= 7.;
        }
    }
    if let Some(text) = next
        && super::preserves_markers(base, &text)
        && !super::sentence::drops_phrase(base, &text)
    {
        choose(choices, text, hint, novel && certain);
    }
}

pub(super) fn choose(choices: &mut Vec<Choice>, text: String, hint: &str, promote_new: bool) {
    let mode = choices[0].mode;
    let valid = |c: &Choice| {
        c.mode == mode
            && !c.alternate_split
            && !c.shared
            && c.contextual.is_empty()
            && c.corrected.is_empty()
            && !matches!(c.span, Span::Native(_))
    };
    let k = if let Some(k) = choices.iter().position(|c| c.text == text) {
        if !valid(&choices[k]) {
            return;
        }
        k
    } else if choices.len() > PAGE {
        choices.insert(PAGE, Choice::new(text, mode));
        PAGE
    } else {
        return;
    };
    if k >= PAGE && (!promote_new || !valid(&choices[PAGE - 1])) {
        return;
    }
    if crate::install::industry::loses_match(hint, &choices[0].text, &choices[k].text) {
        return;
    }
    if k >= PAGE {
        choices.swap(PAGE - 1, k);
    }
    choices.swap(0, k.min(PAGE - 1));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keyboard::Mode;

    #[test]
    fn recombines_only_confident_isolated_characters() {
        let base = "今天我在门扣等你回来";
        let alt = "今天我在门口等你会来";
        assert_eq!(
            generate(base, alt, &[5, 8], &[-3., 8., 9., 2.], 0.7).as_deref(),
            Some("今天我在门口等你回来")
        );
        assert!(generate(base, alt, &[5, 8], &[4., 8., 5., 9.], 0.7).is_none());
        assert!(
            generate(
                base,
                "今天我在路口等你回来",
                &[4, 5],
                &[-3., -3., 9., 9.],
                0.7
            )
            .is_none()
        );
        assert!(generate(base, "明天我在门扣等你回来", &[0], &[-3., 9.], 0.7).is_none());
    }

    #[test]
    fn expands_beyond_both_paths_only_with_the_matching_syllable_and_a_clear_lead() {
        let mut decoder = super::super::Decoder::new().unwrap();
        let original = "我在地铁口灯你回家吧";
        let mut options = [original, "我在地铁口登你回家吧", "我在", "我", "地铁", "地"]
            .map(|s| Choice::new(s.into(), Mode::Full))
            .to_vec();
        let hint = "wo zai di tie kou deng ni hui jia ba";
        let test = |options: &mut Vec<Choice>,
                    decoder: &mut super::super::Decoder,
                    sounds: &str,
                    other| {
            expand(options, sounds, &[5], &[-1., 1.], decoder, |_, c| {
                Some(match c {
                    '等' => 8.,
                    '灯' => -1.,
                    '登' => 1.,
                    '凳' => other,
                    '坐' => 18.,
                    _ => 0.,
                })
            });
        };
        test(&mut options, &mut decoder, "deng", 1.);
        assert_eq!(options[0].text, original);
        test(&mut options, &mut decoder, hint, 6.);
        assert_eq!(options[0].text, original);
        for outside in [7.9, 9.] {
            expand(
                &mut options,
                hint,
                &[5],
                &[-1., outside],
                &mut decoder,
                |_, c| Some(if c == '等' { 8. } else { -1. }),
            );
            assert_eq!(options[0].text, original);
        }
        test(&mut options, &mut decoder, hint, 1.);
        assert_eq!(options[0].text, "我在地铁口等你回家吧");
        assert!(options[..PAGE].iter().any(|c| c.text == original));
    }

    #[test]
    fn keeps_protected_and_unseen_predictions_off_the_first_slot() {
        let mut choices: Vec<_> = (0..=PAGE)
            .map(|i| Choice::new(i.to_string(), Mode::Full))
            .collect();
        choices[1].alternate_split = true;
        for text in ["1", "5", "6", "6"] {
            choose(&mut choices, text.to_owned(), "yi", false);
        }
        assert_eq!(choices.len(), PAGE + 2);
        assert_eq!(choices[0].text, "0");
        assert_eq!(choices[PAGE].text, "6");
        choose(&mut choices, "2".to_owned(), "yi", false);
        assert_eq!(choices[0].text, "2");
        assert_eq!(choices[2].text, "0");
    }
}
