use std::time::{Duration, Instant};
pub const SHIFT: u32 = 1;
pub const CTRL: u32 = 4;
pub const ALT: u32 = 8;
pub const SUPER: u32 = 1 << 26;
pub const SHORTCUT: u32 = CTRL | ALT | SUPER | 64 | 128 | (1 << 27) | (1 << 28);
pub const RELEASE: u32 = 1 << 30;
const MODS: [(&str, u32); 4] = [
    ("Ctrl", CTRL),
    ("Alt", ALT),
    ("Shift", SHIFT),
    ("Super", SUPER),
];
const SPECIAL: [(&str, u32); 4] = [
    ("Space", 32),
    ("Pause", 0xff13),
    ("Menu", 0xff67),
    ("AudioRecord", 0x1008ff1c),
];
fn symbol(key: u32) -> u32 {
    if key < 128 {
        (key as u8).to_ascii_uppercase() as u32
    } else {
        key
    }
}
fn chord(key: u32, state: u32) -> Result<String, String> {
    let key = symbol(key);
    let state = (state & (SHORTCUT | SHIFT) & !64) | if state & 64 != 0 { SUPER } else { 0 };
    if state & !(CTRL | ALT | SHIFT | SUPER) != 0 {
        return Err("请换一个组合键".into());
    }
    let function = (0xffbe..=0xffd5).contains(&key);
    let name = if function {
        format!("F{}", key - 0xffbd)
    } else if key < 128 && (key as u8).is_ascii_alphanumeric() {
        (key as u8 as char).to_string()
    } else {
        SPECIAL
            .iter()
            .find(|(_, k)| *k == key)
            .ok_or("请按功能键或组合键")?
            .0
            .to_string()
    };
    if (name.len() == 1 || key == 32) && state & !SHIFT == 0 {
        return Err("请搭配 Ctrl、Alt 或 Super".into());
    }
    if (48..=57).contains(&key) && state & SHIFT != 0 {
        return Err("Shift 会改变数字键".into());
    }
    if (function && key <= 0xffc9 && state & (CTRL | ALT) == CTRL | ALT)
        || (key == 0xffc1 && state == ALT)
        || (key == 32 && state & !SHIFT == SUPER)
    {
        return Err("与桌面快捷键冲突".into());
    }
    let mut parts: Vec<_> = MODS
        .iter()
        .filter_map(|(name, bit)| (state & bit != 0).then_some(*name))
        .collect();
    parts.push(&name);
    Ok(parts.join("+"))
}
fn binding(value: &str) -> Result<(u32, u32), String> {
    let mut parts = value.split('+').map(str::trim);
    let name = parts.next_back().unwrap_or_default().to_ascii_uppercase();
    let mut mask = 0;
    for p in parts {
        let (_, m) = MODS
            .iter()
            .find(|(n, _)| p.eq_ignore_ascii_case(n))
            .ok_or("组合键无效")?;
        if mask & m != 0 {
            return Err("修饰键重复".into());
        }
        mask |= m
    }
    let key = if name.len() == 1 {
        name.as_bytes()[0] as u32
    } else if let Some(f) = name
        .strip_prefix('F')
        .and_then(|n| n.parse::<u32>().ok())
        .filter(|k| (1..=24).contains(k))
    {
        0xffbd + f
    } else {
        SPECIAL
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(&name))
            .ok_or("快捷键无效")?
            .1
    };
    Ok((key, mask))
}
pub fn normalize(s: &str) -> Result<String, String> {
    let (k, m) = binding(s)?;
    chord(k, m)
}
pub fn capture(key: u32, state: u32) -> Result<Option<String>, String> {
    if matches!(key, 0xffe1..=0xffee | 0xfe03) {
        Ok(None)
    } else {
        chord(key, state).map(Some)
    }
}
pub fn test_key(key: &str) -> String {
    normalize(&format!("Ctrl+{key}")).unwrap_or_else(|_| {
        if key == "Ctrl+F8" {
            "Ctrl+Shift+F8"
        } else {
            "Ctrl+F8"
        }
        .into()
    })
}
#[derive(Debug, PartialEq)]
pub enum Action {
    Start(bool),
    Stop,
    Swallow,
}
#[derive(Default)]
pub struct Tracker {
    down: Vec<(u32, u32)>,
    armed: Option<(u32, u32, Instant)>,
    shortcuts: Option<(String, [(u32, u32); 2])>,
}
impl Tracker {
    pub fn consume(&mut self, key: u32, code: u32) {
        self.down.push((symbol(key), code))
    }
    pub fn disarm(&mut self) {
        self.armed = None
    }
    pub fn holding(&self) -> bool {
        self.armed
            .is_some_and(|(_, _, deadline)| Instant::now() >= deadline)
    }
    pub fn feed(
        &mut self,
        value: &str,
        gesture: &str,
        key: u32,
        code: u32,
        state: u32,
    ) -> Option<Action> {
        let key = symbol(key);
        let held = self.down.iter().position(|&(k, c)| {
            if c != 0 && code != 0 {
                c == code
            } else {
                k == key
            }
        });
        if state & RELEASE != 0 {
            let (k, c) = self.down.swap_remove(held?);
            if self.armed.is_some_and(|(a, b, _)| (a, b) == (k, c)) {
                let stop = self.holding();
                self.disarm();
                if stop {
                    return Some(Action::Stop);
                }
            }
            return Some(Action::Swallow);
        }
        if held.is_some() {
            return Some(Action::Swallow);
        }
        if self.shortcuts.as_ref().is_none_or(|(v, _)| v != value) {
            self.shortcuts = Some((
                value.into(),
                [binding(value).ok()?, binding(&test_key(value)).ok()?],
            ))
        }
        let mods = (state & (SHORTCUT | SHIFT) & !64) | if state & 64 != 0 { SUPER } else { 0 };
        let test = self
            .shortcuts
            .as_ref()?
            .1
            .iter()
            .position(|&v| v == (key, mods))?
            == 1;
        self.consume(key, code);
        if !test && gesture != "toggle" {
            self.armed = Some((
                key,
                code,
                Instant::now() + Duration::from_millis(if gesture == "hold" { 0 } else { 350 }),
            ))
        }
        Some(Action::Start(test))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shortcuts() {
        assert_eq!(normalize("shift+ctrl+r").unwrap(), "Ctrl+Shift+R");
        for v in [
            "Super+Space",
            "Alt+F4",
            "Ctrl+Alt+F1",
            "Shift+6",
            "R",
            "Ctrl+Ctrl+R",
            "F25",
        ] {
            assert!(normalize(v).is_err())
        }
        let mut t = Tracker::default();
        for (state, expected) in [
            (CTRL, Action::Start(false)),
            (0, Action::Swallow),
            (RELEASE, Action::Stop),
        ] {
            assert_eq!(t.feed("Ctrl+R", "hold", 114, 27, state), Some(expected))
        }
    }
}
