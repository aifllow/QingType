use super::{Engine, PAGE};
use crate::{
    hotkeys::{ALT, Action, CTRL, RELEASE, SHIFT, SHORTCUT},
    keyboard::MAX_KEYS,
};
use std::time::Instant;

const BACK: u32 = 0xff08;
const TAB: u32 = 0xff09;
const ENTER: u32 = 0xff0d;
const ESC: u32 = 0xff1b;
const HOME: u32 = 0xff50;
const LEFT: u32 = 0xff51;
const UP: u32 = 0xff52;
const RIGHT: u32 = 0xff53;
const DOWN: u32 = 0xff54;
const PG_UP: u32 = 0xff55;
const PG_DOWN: u32 = 0xff56;
const END: u32 = 0xff57;
const KEYPAD_ENTER: u32 = 0xff8d;
const DELETE: u32 = 0xffff;
const SHIFT_L: u32 = 0xffe1;
const SHIFT_R: u32 = 0xffe2;
const SPACE: u32 = 32;

fn edit_name(key: u32) -> &'static str {
    match key {
        BACK => "BackSpace",
        LEFT => "Left",
        RIGHT => "Right",
        TAB => "Tab",
        HOME => "Home",
        END => "End",
        DELETE => "Delete",
        _ => "",
    }
}
#[derive(Default)]
pub(super) struct Keys {
    pub latin: bool,
    literal: bool,
    shift: Option<Instant>,
    single: bool,
    double: bool,
    digit: bool,
}
impl Keys {
    pub fn reset(&mut self) {
        self.shift = None;
        self.literal = false
    }
    pub fn blur(&mut self) {
        *self = Self {
            latin: self.latin,
            ..Self::default()
        }
    }
    fn mark(&mut self, ch: char, digit: bool) -> Option<&'static str> {
        if digit && ".:,".contains(ch) {
            return None;
        }
        Some(match ch {
            '"' => {
                self.double = !self.double;
                if self.double { "“" } else { "”" }
            }
            '\'' => {
                self.single = !self.single;
                if self.single { "‘" } else { "’" }
            }
            ',' => "，",
            '.' => "。",
            '?' => "？",
            '!' => "！",
            ':' => "：",
            ';' => "；",
            '(' => "（",
            ')' => "）",
            '[' => "【",
            ']' => "】",
            '<' => "《",
            '>' => "》",
            '\\' => "、",
            '^' => "……",
            '$' => "￥",
            _ => return None,
        })
    }
}
impl Engine {
    fn insert(&mut self, ch: char) {
        if self.composer.is_empty() && self.context() {
            if self.field.fresh() {
                if self.field.selected {
                    self.composer.break_context()
                }
                self.composer
                    .begin_context(&self.field.left, &self.field.right);
                self.composer.replacing = self.field.selected || self.field.replacement.is_some();
            } else {
                self.request()
            }
        }
        if self.composer.raw().len() >= MAX_KEYS {
            self.notice("请先选词再继续");
            return;
        }
        self.composer.edit(ch.encode_utf8(&mut [0; 4]));
        self.redraw();
    }
    fn shortcut(&mut self, key: u32, code: u32, mods: u32) -> bool {
        if self.composer.transient
            && ((mods == CTRL && matches!(key, 97 | 101 | 107 | 108))
                || (mods == ALT && key == 100))
        {
            self.reset();
            return false;
        }
        if mods == ALT
            && matches!(key, 91 | 93)
            && let Some(text) = self.composer.word_edge(key == 93)
        {
            self.tracker.consume(key, code);
            self.commit(text, false, None);
            return true;
        }
        if mods == CTRL {
            if key == 59 {
                self.switch_mode();
                return true;
            }
            if !self.composer.keys.is_empty() {
                match key {
                    ENTER | KEYPAD_ENTER => self.edit_sentence(),
                    LEFT | RIGHT | BACK => {
                        self.composer.by_syllable(edit_name(key));
                        self.redraw()
                    }
                    DELETE => {
                        let ok = self.composer.forget();
                        self.redraw();
                        self.notice(if ok {
                            "已忘记选词"
                        } else {
                            "候选未学习"
                        })
                    }
                    _ => return false,
                }
                return true;
            }
        }
        self.composer.break_context();
        false
    }
    pub(super) fn key(&mut self, key: u32, code: u32, state: u32) -> bool {
        if self.blocked {
            return false;
        }
        let p = &self.composer.prefs;
        let action = self
            .tracker
            .feed(&p.voice_key, &p.voice_gesture, key, code, state);
        if let Some(action) = action {
            self.keys.shift = None;
            match action {
                Action::Start(test) if self.job.is_none() => {
                    if self.composer.is_empty() {
                        self.start(test)
                    } else {
                        self.tracker.disarm();
                        self.notice("请先选词或取消拼音")
                    }
                }
                Action::Start(_) | Action::Stop => self.stop(),
                Action::Swallow => (),
            }
            return true;
        }
        let shift = matches!(key, SHIFT_L | SHIFT_R);
        if state & RELEASE != 0 {
            if shift
                && self
                    .keys
                    .shift
                    .take()
                    .is_some_and(|t| t.elapsed().as_millis() < 420)
            {
                self.switch_language();
                return true;
            }
            return false;
        }
        self.keys.shift = None;
        let mods = state & (SHORTCUT | SHIFT);
        if matches!(key, 0xffe3..=0xffee | 0xfe03) {
            return false;
        }
        if self.job.is_some() {
            if key == ESC {
                self.reset();
                return true;
            }
            if mods & SHORTCUT != 0 {
                return mods & SHORTCUT == CTRL && matches!(key, BACK | DELETE | HOME..=END);
            }
            if matches!(key, SPACE | TAB | ENTER | KEYPAD_ENTER) {
                if self.previewing() {
                    if key == TAB {
                        self.compare()
                    } else {
                        self.accept()
                    }
                } else {
                    self.tracker.consume(key, code);
                    if key == SPACE && mods == 0 {
                        self.stop()
                    }
                }
                return true;
            }
            return matches!(key, BACK | DELETE | HOME..=END | 33..=126 | 0x1000000..=0x110ffff);
        }
        let composing = !self.composer.keys.is_empty();
        let ch = if key <= 127 { key as u8 as char } else { '\0' };
        if self.plain() && !composing {
            if matches!(key, BACK | DELETE) && mods & SHORTCUT == 0 {
                self.field.navigate(true)
            } else if matches!(key, ENTER | KEYPAD_ENTER | TAB | SPACE | HOME..=END)
                || self.keys.latin
                || self.keys.literal
                || ch.is_ascii_digit()
                || state & (SHORTCUT | 2) != 0
            {
                self.field.navigate(false)
            }
        }
        if mods & SHORTCUT != 0 {
            return self.shortcut(key, code, mods);
        }
        if shift {
            if p.shift && mods == 0 {
                self.keys.shift = Some(Instant::now())
            }
            return false;
        }
        if self.keys.latin || state & 2 != 0 && !composing {
            self.composer.break_context();
            return false;
        }
        if self.composer.transient && key == 0xffc3 {
            self.reset();
            return false;
        }
        if self.keys.literal {
            if matches!(key, SPACE | TAB | ESC | ENTER | KEYPAD_ENTER) {
                self.keys.literal = false
            }
            return key == ESC;
        }
        let digit = std::mem::replace(&mut self.keys.digit, ch.is_ascii_digit());
        if self.composer.starts_literal(ch) {
            self.commit(format!("{}{ch}", self.composer.raw()), false, None);
            self.keys.literal = true;
            return true;
        }
        if composing {
            match key {
                ESC => {
                    self.reset();
                    return true;
                }
                ENTER | KEYPAD_ENTER => {
                    self.commit(self.composer.raw(), self.field.replacement.is_some(), None);
                    return true;
                }
                SPACE => {
                    self.pick(self.composer.pos);
                    return true;
                }
                UP | DOWN | PG_UP | PG_DOWN | 45 | 61 => {
                    self.advance(match key {
                        UP => -1,
                        DOWN => 1,
                        PG_UP | 45 => -(PAGE as isize),
                        _ => PAGE as isize,
                    });
                    return true;
                }
                TAB | BACK | DELETE | LEFT | RIGHT | HOME | END => {
                    self.composer.edit(edit_name(key));
                    self.redraw();
                    return true;
                }
                48..=57 if self.composer.version_digits() => {
                    self.insert(ch);
                    return true;
                }
                49..=53 => {
                    self.keys.digit = false;
                    self.pick(self.composer.pos / PAGE * PAGE + key as usize - 49);
                    return true;
                }
                _ => (),
            }
        }
        if ch.is_ascii_alphabetic() || composing && ch == '\'' {
            self.insert(ch);
            return true;
        }
        let mark = match self.keys.mark(ch, digit) {
            Some(m) => m.to_string(),
            None if composing && ch.is_ascii_graphic() => ch.to_string(),
            None => {
                if ch.is_ascii_graphic() {
                    self.field.navigate(false)
                }
                self.composer.break_context();
                return false;
            }
        };
        let mut text = if composing {
            let c = &mut self.composer;
            c.select(c.pos)
                .or_else(|| c.select(0))
                .unwrap_or_else(|| c.prefix() + &c.keys)
        } else {
            String::new()
        };
        text.push_str(&mark);
        self.commit(text, false, None);
        true
    }
}
