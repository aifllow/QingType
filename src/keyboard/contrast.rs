use super::{
    Choice, PAGE, Span,
    attention::{Block, State, sites},
};
use std::sync::LazyLock;

static MODEL: LazyLock<Option<Block>> =
    LazyLock::new(|| serde_json::from_slice(include_bytes!("../../assets/contrast.json")).ok());

fn allowed(i: usize, pos: &[usize], old: f32, new: f32) -> bool {
    old <= 2.
        && new >= 4.
        && new - old >= 4.
        && (i == 0 || pos[i - 1] + 1 != pos[i])
        && pos.get(i + 1) != Some(&(pos[i] + 1))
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

fn loses_term(base: &str, next: &str, start: usize, term: &str) -> bool {
    base.chars()
        .zip(next.chars())
        .skip(start)
        .zip(term.chars())
        .any(|((a, b), t)| a == t && b != t)
}

pub(super) fn choose(choices: &mut Vec<Choice>, text: String, hint: &str) {
    let mode = choices[0].mode;
    if let Some(k) = choices.iter().position(|c| c.text == text) {
        let c = &choices[k];
        if k < PAGE
            && c.mode == mode
            && !c.alternate_split
            && !c.shared
            && c.contextual.is_empty()
            && c.corrected.is_empty()
            && !matches!(c.span, Span::Native(_))
        {
            if let Some((start, term)) =
                crate::install::industry::embedded(hint, text.chars().count())
                && loses_term(&choices[0].text, &text, start, &term)
            {
                return;
            }
            choices.swap(0, k);
        }
    } else if choices.len() > PAGE {
        choices.insert(PAGE, Choice::new(text, mode));
    }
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
    fn protects_partially_matched_domain_terms() {
        let base = "学习灰合测试方法";
        assert!(loses_term(base, "学习灰合测式方法", 2, "灰盒测试"));
        assert!(!loses_term(base, "学习灰盒测试方法", 2, "灰盒测试"));
        assert!(!loses_term(base, "复习灰合测试方法", 2, "灰盒测试"));
    }

    #[test]
    fn keeps_protected_and_unseen_predictions_off_the_first_slot() {
        let mut choices: Vec<_> = (0..=PAGE)
            .map(|i| Choice::new(i.to_string(), Mode::Full))
            .collect();
        choices[1].alternate_split = true;
        for text in ["1", "5", "6", "6"] {
            choose(&mut choices, text.to_owned(), "");
        }
        assert_eq!(choices.len(), PAGE + 2);
        assert_eq!(choices[0].text, "0");
        assert_eq!(choices[PAGE].text, "6");
        choose(&mut choices, "2".to_owned(), "");
        assert_eq!(choices[0].text, "2");
        assert_eq!(choices[2].text, "0");
    }
}
