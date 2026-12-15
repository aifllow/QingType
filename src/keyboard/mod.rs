mod attention;
mod contrast;
mod editing;
pub mod ime;
mod learning;
mod mixed;
#[cfg(feature = "experimental-msime")]
mod neural;
mod pinyin;
mod semantic;
mod sentence;
mod spelling;

pub use crate::text::terms::TECH;
pub use editing::{View, abbreviate, candidate_index};
pub(crate) use learning::pending_checkpoint;
pub use learning::{clear_learning, learned_count};
pub use spelling::prepare;

use crate::{
    config::{self, Settings},
    text::{self, head, tail},
};
use learning::Memory;
use pinyin::Decoder;
use regex::Regex;
use semantic::Model;
use spelling::Spelling;
use std::{
    path::Path,
    sync::LazyLock,
    time::{Duration, Instant},
};

pub const PAGE: usize = 5;
pub const MAX_KEYS: usize = 1024;
const WINDOW: usize = PAGE * 4;
const RECENT: Duration = Duration::from_secs(12);

fn han(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| matches!(c, '㐀'..='鿿'))
}

fn preserves_markers(a: &str, b: &str) -> bool {
    markers()
        .find_iter(a)
        .map(|m| (m.start(), m.as_str()))
        .eq(markers().find_iter(b).map(|m| (m.start(), m.as_str())))
        && sentence::quantities_match(a, b, true)
        && sentence::quantities_match(b, a, true)
}

fn markers() -> &'static Regex {
    static WORDS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        "今天|明天|昨天|后天|上午|下午|晚上|凌晨|中午|星期|不要|不|没|别|勿|禁止|严禁|禁用|切莫|莫要|未|无|[零〇一二三四五六七八九十百千万亿两]"
    ).unwrap()
    });
    &WORDS
}
fn protected(s: &str) -> Vec<&str> {
    markers().find_iter(s).map(|m| m.as_str()).collect()
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub enum Mode {
    #[default]
    Double,
    Full,
}

impl Mode {
    pub fn other(self) -> Self {
        match self {
            Self::Double => Self::Full,
            Self::Full => Self::Double,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::Double => "double",
        }
    }
}

impl From<&str> for Mode {
    fn from(s: &str) -> Self {
        if s == "full" {
            Self::Full
        } else {
            Self::Double
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
enum Span {
    #[default]
    All,
    Parsed(usize),
    Native(u32),
}

#[derive(Clone, Debug, Default)]
pub struct Choice {
    pub text: String,
    pub corrected: String,
    pub contextual: String,
    pub(crate) shared: bool,
    mode: Mode,
    span: Span,
    alternate_split: bool,
}

impl Choice {
    fn new(text: String, mode: Mode) -> Self {
        Self::native(text, mode, Span::All)
    }
    fn native(text: String, mode: Mode, span: Span) -> Self {
        Self {
            text,
            mode,
            span,
            ..Self::default()
        }
    }
}

fn insert_fix(items: &mut Vec<Choice>, fix: Choice, promote: bool) {
    let leading = items.first().is_some_and(|c| !c.corrected.is_empty());
    let matching = items
        .iter()
        .position(|v| v.mode == fix.mode && v.corrected == fix.corrected);
    if promote && !leading {
        if let Some(i) = matching
            && preserves_markers(&fix.text, &items[i].text)
        {
            items[..=i].rotate_right(1);
        } else {
            items.insert(0, fix);
        }
    } else if matching.is_none() && !items.iter().any(|v| v.text == fix.text) {
        items.insert(2.min(items.len()), fix);
    }
}

struct Reading {
    mode: Mode,
    n: usize,
    complete: bool,
    hint: String,
    choices: Vec<Choice>,
}
struct Part {
    keys: String,
    text: String,
    mode: Mode,
}

#[derive(Default)]
struct Context {
    field: Option<(String, String)>,
    topic: String,
    recent: String,
    boundary: String,
    caret: Option<(i32, i32)>,
    submitted: Option<Instant>,
}

pub struct Composer {
    pub prefs: Settings,
    pub transient: bool,
    pub prose: bool,
    pub keys: String,
    pub hint: String,
    pub cursor: usize,
    pub pos: usize,
    pub choices: Vec<Choice>,
    pub active: Mode,
    pub fixed: Option<Mode>,
    pub personalized: bool,
    pub original_view: bool,
    pub literal_context: bool,
    pub replacing: bool,
    parts: Vec<Part>,
    fragments: Vec<(bool, String)>,
    learn_hint: String,
    expandable: bool,
    covered: bool,
    forgotten: bool,
    context: Context,
    decoder: Decoder,
    memory: Memory,
    spelling: Option<Spelling>,
    ranking: Ranking,
    sentences: Option<sentence::Sentences>,
}

enum Ranking {
    Off,
    Uer(Box<Model>),
    #[cfg(feature = "experimental-msime")]
    Msime(Box<neural::Neural>),
    #[cfg(feature = "experimental-msime")]
    Step(Box<neural::step::Step>),
}

impl Ranking {
    fn load(folder: &Path, enabled: bool) -> Self {
        if !enabled || !folder.is_dir() {
            return Self::Off;
        }
        #[cfg(feature = "experimental-msime")]
        if std::env::var_os("QINGTYPE_MSIME").is_some_and(|v| v == "8")
            && let Some(step) = neural::step::Step::load(folder)
        {
            return Self::Step(Box::new(step));
        }
        #[cfg(feature = "experimental-msime")]
        if std::env::var_os("QINGTYPE_MSIME").is_some_and(|v| v == "1")
            && let Some(ranker) = neural::Neural::load(&folder.join("sentence-model.safetensors"))
        {
            return Self::Msime(Box::new(ranker));
        }
        Model::load(folder).map_or(Self::Off, |m| Self::Uer(Box::new(m)))
    }

    fn uer(&self) -> Option<&Model> {
        if let Self::Uer(model) = self {
            Some(model)
        } else {
            None
        }
    }

    fn clear(&mut self) {
        if let Some(m) = self.uer() {
            m.clear()
        }
        #[cfg(feature = "experimental-msime")]
        if let Self::Step(step) = self {
            step.clear()
        }
    }
    fn width(&self) -> u32 {
        match self {
            #[cfg(feature = "experimental-msime")]
            Self::Msime(_) => 9,
            #[cfg(feature = "experimental-msime")]
            Self::Step(_) => 8,
            _ => PAGE as u32,
        }
    }
}

impl Composer {
    pub fn new(prefs: Settings) -> Result<Self, String> {
        Self::open(prefs, &config::data())
    }

    fn open(prefs: Settings, data: &Path) -> Result<Self, String> {
        let ranking = Ranking::load(&data.join("runtime/context"), prefs.semantic);
        text::lexicon::current();
        crate::install::industry::warmup();
        let mut decoder = Decoder::new()?;
        if prefs.mixed {
            mixed::warmup();
        }
        let spelling = prefs.correct.then(|| Spelling::new(&mut decoder));
        Ok(Self {
            active: Mode::from(prefs.mode.as_str()),
            prefs,
            decoder,
            memory: Memory::new(data),
            spelling,
            sentences: sentence::Sentences::new(ranking.width()),
            ranking,
            transient: false,
            prose: true,
            keys: String::new(),
            hint: String::new(),
            cursor: 0,
            pos: 0,
            choices: vec![],
            fixed: None,
            personalized: false,
            original_view: false,
            literal_context: false,
            replacing: false,
            parts: vec![],
            fragments: vec![],
            learn_hint: String::new(),
            expandable: false,
            covered: false,
            forgotten: false,
            context: Context::default(),
        })
    }

    pub fn semantic_ready(&self) -> bool {
        self.semantic_model().is_some()
    }

    pub fn semantic_model(&self) -> Option<&'static str> {
        match self.ranking {
            Ranking::Off => None,
            Ranking::Uer(_) => Some("UER"),
            #[cfg(feature = "experimental-msime")]
            Ranking::Msime(_) => Some("MSIME-25M"),
            #[cfg(feature = "experimental-msime")]
            Ranking::Step(_) => Some("MSIME-8M"),
        }
    }

    pub fn reload(&mut self, prefs: Settings) {
        if prefs.correct && self.spelling.is_none() {
            self.spelling = Some(Spelling::new(&mut self.decoder));
        }
        if prefs.semantic && !self.semantic_ready() {
            let ranking = Ranking::load(&config::runtime().join("context"), true);
            if ranking.width() != self.ranking.width() {
                self.sentences = sentence::Sentences::new(ranking.width());
            }
            self.ranking = ranking;
        }
        self.prefs = prefs;
        self.break_context();
        self.memory.reload();
    }

    pub fn clear(&mut self) {
        self.decoder.clear();
        if let Some(sentences) = &mut self.sentences {
            sentences.clear();
        }
        self.ranking.clear();
        self.keys.clear();
        self.hint.clear();
        self.learn_hint.clear();
        self.context.field = None;
        self.cursor = 0;
        self.pos = 0;
        self.fixed = None;
        self.active = Mode::from(self.prefs.mode.as_str());
        self.choices.clear();
        self.parts.clear();
        self.fragments.clear();
        self.expandable = false;
        self.personalized = false;
        self.forgotten = false;
        self.covered = false;
        self.original_view = false;
        self.literal_context = false;
        self.replacing = false;
    }

    pub fn break_context(&mut self) {
        self.memory.break_context();
        if let Some(sentences) = &mut self.sentences {
            sentences.clear();
        }
        self.ranking.clear();
        self.context = Context::default();
        // Modifier keys may interrupt a live composition. Its privacy flags last until clear().
    }

    fn expired(&self) -> bool {
        self.context.submitted.is_none_or(|t| t.elapsed() >= RECENT)
    }

    pub fn begin_context(&mut self, left: &str, right: &str) {
        if !self.is_empty() || !self.prose || self.transient || !self.prefs.use_context {
            return;
        }
        let left = tail(left, 96);
        let right = head(right, 48);
        let restricted =
            text::literal_context(left, right) || text::sensitive(left) || text::sensitive(right);
        if restricted || self.expired() || !left.ends_with(&self.context.recent) {
            self.break_context();
        }
        self.literal_context = restricted;
        self.context.field = Some(if restricted {
            Default::default()
        } else {
            (left.into(), right.into())
        });
    }

    pub fn caret_moved(&mut self, x: i32, y: i32) {
        if !self.context.boundary.is_empty()
            && self.is_empty()
            && self.context.caret != Some((x, y))
        {
            if self.context.caret.is_none()
                && self
                    .context
                    .submitted
                    .is_some_and(|t| t.elapsed() < Duration::from_millis(200))
            {
                self.context.caret = Some((x, y));
            } else {
                self.break_context();
            }
        }
    }

    fn preceding(&self) -> &str {
        if self.transient || !self.prose || self.forgotten {
            return "";
        }
        self.context
            .field
            .as_ref()
            .map_or(&self.context.topic, |(left, _)| left)
    }

    fn semantic_prefix(&self) -> String {
        let mut s = tail(&format!("{}{}", self.preceding(), self.prefix()), 12).to_owned();
        for n in 2..=4 {
            let count = s.chars().count();
            for start in 0..count.saturating_sub(n * 3 - 1) {
                let token = s.chars().skip(start).take(n).collect::<String>();
                if han(&token) {
                    while s.contains(&token.repeat(3)) {
                        s = s.replace(&token.repeat(3), &token);
                    }
                }
            }
        }
        s
    }

    fn lookup_prefix(&self) -> String {
        if !self.parts.is_empty() {
            return self.prefix();
        }
        if !self.context.recent.is_empty() {
            return self.context.recent.clone();
        }
        let left = tail(self.preceding(), 2);
        if self.context.field.is_some() && han(left) {
            left.into()
        } else {
            String::new()
        }
    }

    fn auto_space(&self) -> bool {
        self.prefs.spacing
            && self.prefs.mixed
            && self.prose
            && !self.transient
            && !self.literal_context
    }

    pub fn prefix(&self) -> String {
        self.parts.iter().map(|p| p.text.as_str()).collect()
    }
    pub fn raw(&self) -> String {
        self.parts
            .iter()
            .map(|p| p.keys.as_str())
            .chain([self.keys.as_str()])
            .collect()
    }
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty() && self.parts.is_empty()
    }
    pub fn has_prefix(&self) -> bool {
        !self.parts.is_empty()
    }

    fn readings(&mut self, keys: &str, limit: usize) -> Vec<Reading> {
        let primary = self
            .fixed
            .or_else(|| self.parts.last().map(|p| p.mode))
            .unwrap_or_else(|| Mode::from(self.prefs.mode.as_str()));
        if self.fixed.is_some() {
            return self
                .decoder
                .lookup(keys, primary, limit, false)
                .into_iter()
                .collect();
        }
        // Rank parses before running either expensive sentence search.
        let mut layouts = [primary, primary.other()].map(|mode| {
            let (n, hint) = self.decoder.parse(keys, mode).unwrap_or_default();
            let complete = n == keys.len() && !hint.split_whitespace().any(pinyin::initial);
            let full = mode == Mode::Full
                && complete
                && keys.len() >= 5
                && hint.split_whitespace().count() * 2 < keys.len();
            ((complete, n, full, mode == primary), mode, hint)
        });
        layouts.sort_by_key(|layout| std::cmp::Reverse(layout.0));
        let mut result = Vec::with_capacity(2);
        for (i, ((complete, n, _, _), mode, hint)) in layouts.into_iter().enumerate() {
            if n == 0 || !result.is_empty() && (!complete || keys.len() > 24) {
                break;
            }
            let count = if result.is_empty() || limit == 5 {
                limit
            } else {
                1
            };
            if i == 0
                && complete
                && !self.literal_context
                && self.prose
                && !self.transient
                && let Some(s) = &mut self.sentences
            {
                s.prepare(keys, mode, &hint);
            }
            let current = i == 0 && mode != primary;
            if let Some(r) = self
                .decoder
                .reading(keys, mode, count, false, (n, hint), current)
            {
                result.push(r);
            }
        }
        result
    }

    fn custom(&self, lower: &str) -> bool {
        self.prefs.phrases.contains_key(lower) || self.prefs.glossary.contains_key(lower)
    }

    fn personal(&self, raw: &str, hint: &str) -> Vec<String> {
        let lower = raw.to_ascii_lowercase();
        let mut values = vec![];
        if let Some(s) = self.prefs.phrases.get(&lower).filter(|s| !s.is_empty()) {
            values.push(s.clone());
        }
        if let Some(entry) = self.prefs.glossary.get(&lower) {
            values.push(entry.name.clone());
        }
        if self.prefs.learn
            && self.fixed.is_none()
            && raw == lower
            && !self.transient
            && self.prose
            && !self.literal_context
        {
            values.extend(self.memory.lookup(raw, &self.lookup_prefix(), hint));
        }
        values
    }

    fn continuation(&mut self, best: &Reading) -> Option<String> {
        if self.parts.is_empty() || !best.complete {
            return None;
        }
        let all = self.raw().to_ascii_lowercase();
        let reading = self.decoder.lookup(&all, best.mode, 3, true)?;
        let prefix = self.prefix();
        let n = prefix.chars().count();
        let count = reading.hint.split_whitespace().count();
        if !reading
            .hint
            .split_whitespace()
            .skip(n)
            .eq(best.hint.split_whitespace())
        {
            return None;
        }
        reading
            .choices
            .into_iter()
            .find(|c| c.text.chars().count() == count && c.text.starts_with(&prefix))
            .map(|c| c.text[prefix.len()..].to_owned())
    }

    pub fn refresh(&mut self) {
        self.rank(WINDOW);
    }

    fn rank(&mut self, limit: usize) {
        self.pos = 0;
        self.active = self
            .fixed
            .unwrap_or_else(|| Mode::from(self.prefs.mode.as_str()));
        self.hint.clear();
        self.learn_hint.clear();
        self.fragments.clear();
        let raw = self.keys.clone();
        let lower = raw.to_ascii_lowercase();
        let mixed = self.prefs.mixed && self.fixed.is_none();
        let mut readings = if mixed && raw != lower {
            vec![]
        } else {
            self.readings(&lower, limit)
        };
        let best = readings.first();
        let exact = best.is_some_and(|r| r.complete);
        self.expandable = limit < 100 && best.is_some_and(|r| r.choices.len() >= limit);
        if let Some(r) = best {
            self.hint.clone_from(&r.hint);
            self.active = r.mode;
            if exact {
                self.learn_hint.clone_from(&r.hint);
            }
        }
        let active = self.active;
        let lexicon = text::lexicon::current();
        let mut extra = Vec::new();
        let mut items: Vec<_> = self
            .personal(&raw, &self.learn_hint)
            .into_iter()
            .map(|s| Choice::new(s, active))
            .collect();
        self.personalized = !items.is_empty() && !self.custom(&lower);
        if raw == lower && !self.literal_context && self.fixed.is_none() {
            let code = self.learn_hint.replace(' ', "");
            if let Some(phrase) = lexicon.phrase(&code).or_else(|| lexicon.phrase(&raw)) {
                items.push(Choice::new(phrase.into(), active));
            }
            let mut collect = |key: &str| {
                extra.extend(
                    crate::install::industry::lookup(key)
                        .into_iter()
                        .map(|(s, w)| (s, w, false)),
                );
                extra.extend(
                    lexicon
                        .supplement
                        .get(key)
                        .cloned()
                        .map(|(s, w)| (s, w, w < 32)),
                );
            };
            collect(&raw);
            if !code.is_empty() && code != raw {
                collect(&code)
            }
            extra.sort_by_key(|(_, weight, _)| std::cmp::Reverse(*weight));
        }
        let preserve = items.len();
        if mixed && let Some(s) = self.suggest_mixed(&raw, &lower, best) {
            items.push(Choice::new(s, active));
        }
        self.covered = !items.is_empty() || best.is_some_and(|r| r.n == raw.len());
        let can_correct = items.is_empty()
            && self.prefs.correct
            && self.fixed.is_none()
            && self.fragments.is_empty();
        let mut displaced = None;
        let mut adapted = false;
        let prefix = self.semantic_prefix();
        let mut review = self.prefs.semantic
            && prefix.is_empty()
            && self.prose
            && !self.transient
            && !self.literal_context
            && !self.replacing
            && !self.original_view
            && !self.forgotten
            && self.parts.is_empty();
        if !readings.is_empty() {
            let mut best = readings.remove(0);
            if best.n < raw.len() {
                items.push(Choice::new(raw.clone(), active));
            }
            if let Some(tail) = self.continuation(&best) {
                items.push(Choice::new(tail, active));
            }
            if self.fixed.is_none() && exact && items.is_empty() && han(&best.choices[0].text) {
                if self.prefs.learn
                    && !self.transient
                    && self.prose
                    && !self.literal_context
                    && let Some((revised, manual)) =
                        self.memory.adapt(&raw, &best, &self.lookup_prefix())
                {
                    review = false;
                    if !revised.is_empty() {
                        adapted = true;
                        items.push(Choice::new(revised, active));
                    }
                    if !manual.is_empty() {
                        adapted = true;
                        items.push(best.choices[0].clone());
                        items.push(Choice::new(manual, active));
                    }
                }
                let expanded = self.ranking.width() > PAGE as u32
                    && self.prefs.semantic
                    && !self.literal_context
                    && !self.transient
                    && self.prose
                    && items.is_empty();
                let short_page = items.len() == 1
                    && best.choices.get(PAGE - 2).is_none_or(|c| {
                        c.text.chars().count() != best.choices[0].text.chars().count()
                    });
                let paths = self
                    .sentences
                    .as_mut()
                    .filter(|_| !self.literal_context && (items.is_empty() || short_page))
                    .map(|s| s.combine(&raw, &mut best, expanded))
                    .unwrap_or_default();
                if items.is_empty() && self.prefs.semantic {
                    let original = best.choices[0].clone();
                    let n = best.hint.split_whitespace().count();
                    match &mut self.ranking {
                        #[cfg(feature = "experimental-msime")]
                        Ranking::Step(step) if expanded => step.promote(&prefix, &mut best),
                        #[cfg(feature = "experimental-msime")]
                        Ranking::Msime(model) if expanded => {
                            model.promote(&prefix, &mut best.choices, n)
                        }
                        Ranking::Uer(model)
                            if !paths.agreed && prefix.is_empty() && (10..=12).contains(&n) =>
                        {
                            if review
                                && let Some(alt) = best.choices.get(1)
                                && alt.text.chars().count() == n
                            {
                                model.review(
                                    &mut best.choices,
                                    1,
                                    paths.margin,
                                    &best.hint,
                                    &mut self.decoder,
                                    paths.votes,
                                );
                            }
                        }
                        Ranking::Uer(model) if !paths.agreed || !prefix.is_empty() => {
                            model.promote(&prefix, &mut best.choices, n)
                        }
                        _ => (),
                    }
                    if self.context.field.is_some()
                        && !self.preceding().is_empty()
                        && original.text != best.choices[0].text
                    {
                        displaced = Some(original);
                    }
                }
                if review {
                    paths.supplement(&mut best);
                }
            }
            let mut main = best.choices.into_iter();
            items.extend(main.by_ref().take(
                if exact && best.hint.split_whitespace().count() >= 5 {
                    5
                } else {
                    2
                },
            ));
            if let Some(second) = readings.into_iter().next().filter(|r| r.complete) {
                items.extend(second.choices.into_iter().take(1));
            }
            if mixed {
                if let Some(s) = text::lexicon::current().canonical(&lower) {
                    items.push(Choice::new(s.into(), active));
                }
                if mixed::english(&lower) {
                    items.push(Choice::new(raw.clone(), active));
                }
            }
            items.extend(main);
        }
        #[cfg(feature = "experimental-msime")]
        if can_correct
            && !adapted
            && !self.has_prefix()
            && !self.transient
            && !self.literal_context
            && self.prose
            && self.prefs.semantic
            && extra.is_empty()
            && !self.forgotten
            && (!exact || active == Mode::Full)
            && let Ranking::Step(step) = &mut self.ranking
        {
            step.repair(&prefix, &raw, &mut items, exact);
        }
        if can_correct
            && !adapted
            && let Some(spelling) = &self.spelling
            && let Some((fix, promote, alternate)) = spelling.suggest(
                &raw,
                Mode::from(self.prefs.mode.as_str()),
                !exact,
                &mut self.decoder,
                self.sentences.as_mut(),
                self.ranking
                    .uer()
                    .filter(|_| self.prefs.semantic)
                    .map(|m| (m, prefix.as_str())),
            )
        {
            if items.is_empty() {
                items.push(Choice::new(raw.clone(), active));
            }
            insert_fix(&mut items, fix, promote);
            if let Some(other) = alternate
                && !items.iter().any(|c| c.text == other.text)
            {
                let position = if exact && !promote { PAGE } else { PAGE - 1 };
                items.insert(position.min(items.len()), other);
            }
        }
        if mixed
            && raw.len() >= 4
            && !self.literal_context
            && lexicon.canonical(&lower).is_none()
            && let Some((name, weight)) = lexicon.lookup(&lower)
        {
            let pos = if !exact && weight >= 100 {
                preserve
            } else {
                preserve + 2
            };
            let word = if raw == lower { name } else { &raw };
            items.insert(pos.min(items.len()), Choice::new(word.into(), active));
        }
        let allow_completion = exact && preserve == 0 && extra.is_empty();
        let mut pos = preserve + usize::from(adapted);
        for (word, weight, trend) in extra {
            let len = word.chars().count();
            let strong = len >= 4 && !trend || len == 3 && weight >= 80;
            if !strong {
                pos = pos.max(1)
            }
            if items.iter().take(pos).any(|c| c.text == word) {
                continue;
            }
            items.insert(pos.min(items.len()), Choice::new(word, active));
            self.covered = true;
            pos += 1;
        }
        items.push(Choice::new(raw, active));
        self.choices.clear();
        for item in items {
            if !self.choices.iter().any(|c| c.text == item.text) {
                self.choices.push(item);
            }
        }
        if !adapted
            && self.prose
            && !self.transient
            && !self.literal_context
            && self.fixed.is_none()
            && !self.has_prefix()
            && !self.personalized
            && !self.forgotten
            && !self.custom(&lower)
        {
            self.suggest(displaced, allow_completion, review);
            self.suggest_initials();
        }
    }

    fn suggest_initials(&mut self) {
        let keys = &self.keys;
        if !(3..=6).contains(&keys.len())
            || !keys.bytes().all(|b| b"bpmfdtnlgkhjqxrzcsyw".contains(&b))
            || self.replacing
            || self.original_view
            || self.prefs.mixed && mixed::english(keys)
            || self
                .choices
                .iter()
                .take(PAGE)
                .any(|c| c.shared || !c.contextual.is_empty() || !c.corrected.is_empty())
            || self.choices.get(PAGE - 1).is_some_and(|c| c.text == *keys)
        {
            return;
        }
        let Some(word) = self.sentences.as_mut().and_then(|s| s.initials(keys)) else {
            return;
        };
        if han(&word) && !self.choices.iter().any(|c| c.text == word) {
            self.choices.insert(
                (PAGE - 1).min(self.choices.len()),
                Choice {
                    alternate_split: true,
                    ..Choice::new(word, Mode::Full)
                },
            );
        }
    }

    fn suggest(&mut self, displaced: Option<Choice>, allow_completion: bool, review: bool) {
        let first = &self.choices[0];
        if !first.corrected.is_empty() {
            return;
        }
        let whole = !self.learn_hint.is_empty()
            && han(&first.text)
            && first.text.chars().count() == self.learn_hint.split_whitespace().count();
        let after = self.context.field.as_ref().map_or("", |(_, s)| s.as_str());
        let source = if whole { &first.text } else { &self.keys };
        if self.prefs.shared()
            && (whole || self.prefs.mixed && self.learn_hint.is_empty())
            && let Some((target, score)) =
                text::preferred(&self.prefs, source, self.preceding(), after)
            && target != first.text
        {
            let mut suggestion = Choice::new(target, first.mode);
            suggestion.contextual = source.clone();
            suggestion.shared = true;
            self.choices.retain(|c| c.text != suggestion.text);
            if score >= 4 && self.choices[0].text != suggestion.contextual {
                self.choices.retain(|c| c.text != suggestion.contextual);
                self.choices
                    .insert(0, Choice::new(suggestion.contextual.clone(), self.active));
            }
            self.choices.insert(usize::from(score < 4), suggestion);
            return;
        }
        if !whole {
            return;
        }
        let changed = text::suggest(&first.text, &self.prefs, self.preceding(), after);
        let (revised, original) = match (changed, displaced) {
            (Some(value), _) if !value.is_empty() && value != first.text => (value, first.clone()),
            (_, Some(old)) => (first.text.clone(), old),
            _ if allow_completion => return self.complete_sentence(review),
            _ => return,
        };
        let mut suggestion = Choice::new(revised, first.mode);
        suggestion.contextual = original.text.clone();
        self.choices
            .retain(|c| c.text != suggestion.text && c.text != original.text);
        self.choices.splice(..0, [suggestion, original]);
    }

    fn complete_sentence(&mut self, review: bool) {
        let first = &self.choices[0];
        let n = first.text.chars().count();
        if n < 5
            || self.replacing
            || self.original_view
            || first.alternate_split
            || self
                .choices
                .iter()
                .take(PAGE)
                .any(|c| c.shared || !c.contextual.is_empty())
            || self
                .choices
                .get(PAGE - 1)
                .is_some_and(|c| !c.corrected.is_empty())
        {
            return;
        }
        if n > 12 {
            if let Some(model) = &mut self.sentences {
                model.extend(
                    &self.keys,
                    &self.learn_hint,
                    &mut self.choices,
                    self.ranking
                        .uer()
                        .filter(|_| review)
                        .map(|model| (model, &mut self.decoder)),
                );
            }
            return;
        }
        let Some((start, term)) = crate::install::industry::embedded(&self.learn_hint, n) else {
            return;
        };
        if !first
            .text
            .chars()
            .skip(start)
            .zip(term.chars())
            .any(|(a, b)| a == b)
            || self
                .choices
                .iter()
                .take(PAGE)
                .any(|c| c.text.contains(&term))
        {
            return;
        }
        let mut text = first.text.clone();
        let start = start * '字'.len_utf8();
        text.replace_range(start..start + term.len(), &term);
        if preserves_markers(&first.text, &text) && !self.choices.iter().any(|c| c.text == text) {
            self.choices.insert(
                (PAGE - 1).min(self.choices.len()),
                Choice::new(text, self.active),
            );
        }
    }
}

#[cfg(test)]
mod tests;
