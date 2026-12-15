use super::{Choice, Composer, MAX_KEYS, PAGE, Part, Span, han, pinyin};
use crate::text::{self, tail};
use std::time::Instant;
use unicode_width::UnicodeWidthChar;

pub struct View {
    pub text: String,
    pub cursor: usize,
    pub start: usize,
    pub preview: bool,
}

pub fn abbreviate(value: &str, cells: usize) -> String {
    let width = |c: char| c.width().unwrap_or(1);
    if value.len() <= cells || value.chars().map(width).sum::<usize>() <= cells {
        return value.into();
    }
    if cells < 2 {
        return String::new();
    }
    let mut remaining = (cells - 2) / 2;
    let mut prefix = 0;
    for c in value.chars() {
        if width(c) > remaining {
            break;
        }
        remaining -= width(c);
        prefix += c.len_utf8();
    }
    remaining += (cells - 2).div_ceil(2);
    let mut suffix = value.len();
    for c in value[prefix..].chars().rev() {
        if width(c) > remaining {
            break;
        }
        remaining -= width(c);
        suffix -= c.len_utf8();
    }
    format!("{}…{}", &value[..prefix], &value[suffix..])
}

pub fn candidate_index(position: usize, index: usize) -> Option<usize> {
    let base = position / PAGE * PAGE;
    if index < PAGE {
        base.checked_add(index)
    } else {
        (index / PAGE == position / PAGE).then_some(index)
    }
}

impl Composer {
    pub fn edit(&mut self, key: &str) {
        if self.is_empty() && self.context.field.is_none() && self.expired() {
            self.break_context();
        }
        match key {
            "Left" | "Right" | "Home" | "End" => {
                self.original_view = true;
                self.cursor = match key {
                    "Left" => self.cursor.saturating_sub(1),
                    "Right" => (self.cursor + 1).min(self.keys.len()),
                    "Home" => 0,
                    _ => self.keys.len(),
                };
                return;
            }
            "BackSpace" if self.cursor == 0 => {
                if let Some(part) = self.parts.pop() {
                    self.cursor = part.keys.len();
                    self.keys.insert_str(0, &part.keys);
                }
            }
            "BackSpace" => {
                self.cursor -= 1;
                self.keys.remove(self.cursor);
            }
            "Delete" => {
                self.original_view = true;
                if self.cursor < self.keys.len() {
                    self.keys.remove(self.cursor);
                }
            }
            "Tab" => self.fixed = Some(self.fixed.unwrap_or(self.active).other()),
            _ => {
                if key.len() != 1
                    || !key.as_bytes()[0].is_ascii_alphanumeric() && key != "'"
                    || self.raw().len() >= MAX_KEYS
                {
                    return;
                }
                if self.cursor == self.keys.len() {
                    self.original_view = false;
                }
                self.keys.insert_str(self.cursor, key);
                self.cursor += 1;
            }
        }
        self.after_edit();
    }

    fn after_edit(&mut self) {
        if self.keys.is_empty()
            && let Some(part) = self.parts.pop()
        {
            self.keys = part.keys;
            self.cursor = self.keys.len();
        }
        if self.keys.is_empty() {
            self.clear();
        } else {
            self.refresh();
        }
    }

    fn boundaries(&mut self) -> Vec<usize> {
        let mut bounds = vec![0];
        let mut offset = 0;
        let pieces = if self.fragments.is_empty() {
            vec![(false, self.keys.clone())]
        } else {
            self.fragments.clone()
        };
        for (latin, piece) in pieces {
            if latin {
                bounds.push(offset + piece.len());
            } else {
                let keys = piece.to_ascii_lowercase();
                let mode = if self.fragments.is_empty() {
                    self.active
                } else {
                    self.readings(&keys, 5)
                        .first()
                        .map_or(self.active, |r| r.mode)
                };
                let points = self
                    .decoder
                    .parse(&keys, mode)
                    .and_then(|(n, hint)| {
                        pinyin::offsets(
                            &keys[..n],
                            mode,
                            &hint.split_whitespace().collect::<Vec<_>>(),
                        )
                    })
                    .unwrap_or_default();
                for pos in points.into_iter().skip(1).chain([keys.len()]) {
                    let end = offset + pos;
                    let start = *bounds.last().unwrap();
                    if end > start + 7 {
                        bounds.extend(start + 1..end);
                    }
                    if end > start {
                        bounds.push(end);
                    }
                }
            }
            offset += piece.len();
        }
        bounds
    }

    pub fn by_syllable(&mut self, key: &str) {
        self.original_view = true;
        let bounds = self.boundaries();
        let prior = bounds
            .iter()
            .copied()
            .rev()
            .find(|&n| n < self.cursor)
            .unwrap_or(0);
        match key {
            "Left" => self.cursor = prior,
            "Right" => {
                self.cursor = bounds
                    .into_iter()
                    .find(|&n| n > self.cursor)
                    .unwrap_or(self.keys.len())
            }
            "BackSpace" if self.cursor == 0 => self.edit("BackSpace"),
            "BackSpace" => {
                self.keys.drain(prior..self.cursor);
                self.cursor = prior;
                self.after_edit();
            }
            _ => {}
        }
    }

    pub fn move_by(&mut self, delta: isize) {
        let wanted = self.pos.saturating_add_signed(delta);
        if self.expandable && wanted >= self.choices.len().saturating_sub(PAGE) {
            self.rank(100);
        }
        self.pos = wanted.min(self.choices.len().saturating_sub(1));
    }

    pub fn forget(&mut self) -> bool {
        if !self.prefs.learn
            || self.choices.is_empty()
            || self.custom(&self.keys.to_ascii_lowercase())
            || self.transient
            || !self.prose
            || self.literal_context
        {
            return false;
        }
        let item = &self.choices[self.pos];
        if item.shared {
            if text::forget_habit(&item.contextual, &item.text).is_err() {
                return false;
            }
        } else if !self.memory.forget(
            &self.keys,
            &item.text,
            &self.lookup_prefix(),
            &self.learn_hint,
        ) {
            return false;
        }
        self.context.recent.clear();
        self.context.topic.clear();
        self.forgotten = true;
        self.refresh();
        true
    }

    pub fn presentation(&self, item: &Choice) -> String {
        if !self.auto_space() {
            return self.prefix() + &item.text;
        }
        let output = if self.has_prefix() {
            text::join(&[self.prefix(), item.text.clone()])
        } else {
            item.text.clone()
        };
        if let Some((left, right)) = &self.context.field {
            text::around(&output, left, right)
        } else if !self.context.boundary.is_empty() {
            text::around(&output, &self.context.boundary, "")
        } else {
            output
        }
    }

    pub fn view(&self, inline: bool) -> View {
        let prefix = self.prefix();
        let start = prefix.chars().count();
        if let Some(item) = self.choices.get(self.pos)
            && inline
            && self.prefs.long_preview
            && self.cursor == self.keys.len()
            && !self.original_view
            && self.covered
            && (self.pos == 0
                || matches!(item.span, Span::All)
                || item.text.chars().count() == self.hint.split_whitespace().count())
        {
            let rendered = self.presentation(item);
            let spaced = rendered.starts_with(' ')
                || rendered.ends_with(' ')
                || !self.fragments.is_empty() && !item.text.is_ascii();
            let long = item.text != self.keys
                && !item.text.is_ascii()
                && (self.keys.len() >= 18 || item.text.chars().count() >= 12);
            if spaced || long || !item.contextual.is_empty() {
                let mark = rendered
                    .rfind(&item.text)
                    .map_or(start, |i| rendered[..i].chars().count());
                return View {
                    cursor: rendered.chars().count(),
                    text: rendered,
                    start: mark,
                    preview: true,
                };
            }
        }
        View {
            text: prefix + &self.keys,
            cursor: start + self.cursor,
            start,
            preview: false,
        }
    }

    fn learn(&mut self, pos: usize, item: &Choice) {
        let raw = self.raw();
        let original = &self.choices[0];
        let output = self.prefix() + &item.text;
        if !self.prefs.learn
            || self.transient
            || !self.prose
            || self.literal_context
            || self.replacing
            || !item.corrected.is_empty()
            || !item.contextual.is_empty()
            || item.text == original.contextual
            || !han(&output)
            || self.custom(&self.keys.to_ascii_lowercase())
            || !raw.bytes().all(|b| b.is_ascii_lowercase() || b == b'\'')
        {
            self.break_context();
            return;
        }
        let external_pair = self.context.recent.is_empty()
            && !self.has_prefix()
            && output.chars().count() <= 2
            && self.context.field.is_some()
            && han(tail(self.preceding(), 1));
        if !external_pair {
            let segmented = self.has_prefix();
            let mode = item.mode;
            let mut hint = String::new();
            if !segmented && !item.alternate_split && mode == self.active {
                hint.clone_from(&self.learn_hint);
            } else if segmented
                && !item.alternate_split
                && self.parts.iter().all(|p| p.mode == mode)
                && let Some((n, h)) = self.decoder.parse(&raw, mode)
                && n == raw.len()
                && !h.split_whitespace().any(pinyin::initial)
            {
                hint = h;
            }
            let previous = if pos > 0 && !segmented && original.corrected.is_empty() {
                original.text.as_str()
            } else {
                ""
            };
            self.parts.push(Part {
                keys: self.keys.clone(),
                text: item.text.clone(),
                mode,
            });
            self.memory.record(
                &self.parts,
                pos > 0 || segmented,
                &self.context.recent,
                &hint,
                previous,
            );
        }
        self.context.recent = tail(&output, 2).into();
        if self.prefs.semantic {
            self.context.topic = tail(&(self.context.topic.clone() + &output), 12).into();
        }
        self.context.submitted = Some(Instant::now());
    }

    pub(crate) fn word_edge(&mut self, last: bool) -> Option<String> {
        let item = self.choices.get(self.pos)?;
        if self.keys.is_empty()
            || self.has_prefix()
            || self.transient
            || !self.prose
            || self.literal_context
            || self.replacing
            || self.original_view
            || !han(&item.text)
            || !(2..=4).contains(&item.text.chars().count())
        {
            return None;
        }
        let keys = self.keys.to_ascii_lowercase();
        if self.decoder.consumed(&keys, item.mode, item.span)? != keys.len() {
            return None;
        }
        let mut chars = item.text.chars();
        let ch = if last {
            chars.next_back()
        } else {
            chars.next()
        }?;
        Some(self.presentation(&Choice::new(ch.into(), item.mode)))
    }

    pub fn select(&mut self, pos: usize) -> Option<String> {
        let item = self.choices.get(pos)?.clone();
        let used = self
            .decoder
            .consumed(&self.keys.to_ascii_lowercase(), item.mode, item.span)?;
        if used < self.keys.len() {
            self.parts.push(Part {
                keys: self.keys.drain(..used).collect(),
                text: item.text,
                mode: item.mode,
            });
            self.cursor = self.keys.len();
            self.refresh();
            return None;
        }
        let output = self.presentation(&item);
        let spacing = self.auto_space();
        self.learn(pos, &item);
        if spacing {
            let last = output.split_whitespace().next_back().unwrap_or("");
            self.context.boundary = if output.ends_with(char::is_whitespace) {
                ""
            } else if han(tail(&output, 1)) {
                "字"
            } else if last.len() == 1 && last.as_bytes()[0].is_ascii_uppercase() {
                last
            } else if last.ends_with(|c: char| c.is_ascii_alphanumeric() || matches!(c, '+' | '#'))
                && last.bytes().any(|b| b.is_ascii_alphabetic())
                && !text::literal_context(last, "")
            {
                "abc"
            } else {
                ""
            }
            .to_owned();
            self.context.caret = None;
            self.context.submitted = Some(Instant::now());
        }
        self.clear();
        Some(output)
    }
}
