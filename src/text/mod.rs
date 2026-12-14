mod field;
pub(crate) mod habits;
pub mod lexicon;
pub mod rank;
mod referents;
mod spacing;
pub(crate) mod table;
pub(crate) mod terms;
mod words;
use crate::config::Settings;
pub use field::Field;
pub use habits::{Learner, clear_habits, forget_habit, habits};
pub use spacing::{join, literal_context, space};
pub use terms::protected_english;
pub use words::{corrections, forget, remember, sensitive, validate};

macro_rules! rx {
    ($pattern:literal) => {{
        static RE: std::sync::LazyLock<regex::Regex> =
            std::sync::LazyLock::new(|| regex::Regex::new($pattern).unwrap());
        &*RE
    }};
}
pub(crate) use rx;
fn han(c: char) -> bool {
    matches!(c,'㐀'..='鿿'|'豈'..='﫿'|'\u{20000}'..='\u{2fa1f}')
}
pub fn head(s: &str, n: usize) -> &str {
    &s[..s.char_indices().nth(n).map_or(s.len(), |(i, _)| i)]
}
pub fn tail(s: &str, n: usize) -> &str {
    &s[s.char_indices()
        .rev()
        .nth(n)
        .map_or(0, |(i, c)| i + c.len_utf8())..]
}

pub fn suggest(s: &str, p: &Settings, left: &str, right: &str) -> Option<String> {
    if !p.use_context || literal_context(left, right) {
        return None;
    }
    let text = replace(s, p, left, right, false);
    (text != s).then_some(text)
}
fn protected<'a>(p: &'a Settings, manual: &'a words::Pairs) -> Vec<&'a str> {
    p.glossary
        .values()
        .flat_map(|v| [v.name.as_str(), v.alias.as_str()])
        .chain(manual.iter().flat_map(|(a, b)| [a.as_str(), b.as_str()]))
        .filter(|s| !s.is_empty())
        .collect()
}
pub(crate) fn preferred(p: &Settings, word: &str, left: &str, right: &str) -> Option<(String, u8)> {
    habits::preferred(word, left, right, &protected(p, &words::snapshot()))
}
pub(crate) fn with_reserved<T>(p: &Settings, f: impl FnOnce(&[&str]) -> T) -> T {
    let manual = words::snapshot();
    let mut names = protected(p, &manual);
    let learned = if p.shared() {
        habits::protected_spellings()
    } else {
        vec![]
    };
    names.extend(learned.iter().map(String::as_str));
    f(&names)
}
fn replace(s: &str, p: &Settings, left: &str, right: &str, spoken: bool) -> String {
    let manual = words::snapshot();
    let protected = protected(p, &manual);
    let mut value = words::apply(s, p, &manual, left, right);
    if value == s && p.shared() {
        value = habits::apply(s, left, right, &protected, spoken)
    }
    if spoken {
        let (before, after) = if p.use_context {
            (left, right)
        } else {
            ("", "")
        };
        value = terms::resolve(value, &protected, before, after, p.shared());
    }
    if p.semantic {
        referents::resolve(&value, left, right, &protected)
    } else {
        value
    }
}
pub fn smart(s: &str, p: &Settings, left: &str, right: &str) -> String {
    if literal_context(left, right) {
        return s.into();
    }
    finish(replace(s, p, left, right, true), p, left, right)
}

pub(crate) fn finish(value: String, p: &Settings, left: &str, right: &str) -> String {
    if p.spacing {
        let names: Vec<_> = p.glossary.values().map(|v| v.name.as_str()).collect();
        spacing::format_names(&value, left, right, &names)
    } else {
        value
    }
}
pub fn around(text: &str, before: &str, after: &str) -> String {
    spacing::format_names(text, before, after, &[text])
}
