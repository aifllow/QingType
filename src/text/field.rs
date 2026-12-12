use super::{head, tail};
use std::time::Instant;

#[derive(Default)]
pub struct Field {
    pub left: String,
    pub right: String,
    pub selected: bool,
    pub replacement: Option<String>,
    cursor: Option<usize>,
    owner: Option<Span>,
    pending: Option<(Span, Option<String>)>,
    erasing: bool,
}
struct Span {
    start: usize,
    text: String,
    prefix: String,
    suffix: String,
    time: Instant,
}
impl Span {
    fn matches(&self, s: &str, value: &str) -> bool {
        s.get(..self.start)
            .is_some_and(|a| tail(a, 16) == self.prefix)
            && s[self.start..]
                .strip_prefix(value)
                .is_some_and(|b| head(b, 16) == self.suffix)
            && self.time.elapsed().as_secs() < 90
    }
    fn replaced(&self, s: &str, pos: usize, insert: &str) -> Option<String> {
        let offset = pos.checked_sub(self.start)?;
        let rest = self.text.get(offset..)?;
        for (i, c) in rest.char_indices().take(12) {
            let end = i + c.len_utf8();
            let value = format!("{}{insert}{}", &self.text[..offset], &rest[end..]);
            if self.matches(s, &value) {
                return Some(rest[..end].into());
            }
        }
        None
    }
}
pub struct Correction {
    pub old: String,
    pub new: String,
    pub before: String,
    pub after: String,
}
impl Field {
    pub fn fresh(&self) -> bool {
        self.cursor.is_some()
    }
    pub fn navigate(&mut self, deleting: bool) {
        *self = Self {
            owner: self.owner.take(),
            erasing: deleting,
            ..Self::default()
        }
    }
    pub fn submit(&mut self, text: &str, alternative: Option<String>) {
        let kept = tail(text, 256);
        let prefix = format!(
            "{}{}",
            tail(&self.left, 16),
            &text[..text.len() - kept.len()]
        );
        let span = Span {
            start: self.cursor.unwrap_or_default() + text.len() - kept.len(),
            text: kept.into(),
            prefix: tail(&prefix, 16).into(),
            suffix: head(&self.right, 16).into(),
            time: Instant::now(),
        };
        let old = self
            .replacement
            .take()
            .or(if self.selected { None } else { alternative });
        if self.selected || self.erasing || text.chars().count() > 12 {
            self.owner = None
        }
        self.navigate(false);
        self.pending = Some((span, old));
    }
    pub fn update(&mut self, s: &str, cursor: usize, anchor: usize) -> Option<Correction> {
        let (a, b) = (cursor.min(anchor), cursor.max(anchor));
        let left = head(s, a);
        let right = &s[head(s, b).len()..];
        let pos = left.len();
        self.cursor = Some(pos);
        self.selected = a != b;
        self.left = tail(left, 20000).into();
        self.right = head(right, 48).into();
        self.replacement = None;
        if let Some((mut span, mut old)) = self.pending.take() {
            let prior = self.owner.take();
            if self.selected {
                return None;
            }
            if pos != span.start + span.text.len() || !span.matches(s, &span.text) {
                let start = pos.checked_sub(span.text.len())?;
                old = Some(prior?.replaced(s, start, &span.text)?);
                span.start = start;
                span.prefix = tail(s.get(..start)?, 16).into();
                span.suffix = head(right, 16).into();
            }
            let start = span.start;
            let new = span.text.trim().to_string();
            self.owner = Some(span);
            let old = old?.trim().to_owned();
            return (new != old && (2..=12).contains(&new.chars().count())).then(|| Correction {
                new,
                old,
                before: tail(&s[..start], 96).into(),
                after: self.right.clone(),
            });
        }
        if let Some(owner) = &self.owner {
            if owner.matches(s, &owner.text) {
                self.erasing = false;
                if self.selected
                    && b - a <= 12
                    && pos >= owner.start
                    && s.len() - right.len() <= owner.start + owner.text.len()
                {
                    self.replacement = Some(s[pos..s.len() - right.len()].into());
                }
            } else {
                if self.erasing && !self.selected {
                    self.replacement = owner.replaced(s, pos, "")
                }
                if self.replacement.is_none() {
                    self.owner = None
                }
            }
        }
        None
    }
}
#[test]
fn echo() {
    let mut f = Field::default();
    f.update("请", 1, 1);
    f.submit("处理时间", None);
    f.update("请处理时间", 5, 5);
    f.update("请处理时间", 3, 5);
    f.submit("事件", None);
    let proof = f.update("请处理事件", 5, 5).unwrap();
    assert_eq!(proof.before, "请处理");
    assert_eq!(proof.old, "时间");
    f.submit("时间", Some("事件".into()));
    assert!(f.update("又改了时间", 5, 5).is_none());
}
