use super::{
    Choice, Mode, han,
    pinyin::{self, Decoder},
    semantic::Model,
    sentence::Sentences,
};
use std::{
    collections::{HashMap, HashSet},
    hash::{BuildHasher, RandomState},
    rc::Rc,
    sync::LazyLock,
};

const MAX_WORD: usize = 18;
const MIN_GAIN: f64 = 1.3;
const INF: f64 = f64::INFINITY;

pub fn prepare() -> Result<(), String> {
    let words = Decoder::new()?.lexicon();
    if words.is_empty() {
        return Err("拼写词库为空".into());
    }
    crate::config::write(&crate::config::data().join("spelling.json"), &words)
        .map_err(|e| e.to_string())
}

static NEAR: LazyLock<[[bool; 26]; 26]> = LazyLock::new(|| {
    let mut pos = [(0i32, 0i32); 26];
    for (row, shift, keys) in [(0, 0, "qwertyuiop"), (4, 1, "asdfghjkl"), (8, 3, "zxcvbnm")] {
        for (i, letter) in keys.bytes().enumerate() {
            pos[(letter - b'a') as usize] = (4 * i as i32 + shift, row);
        }
    }
    pos.map(|(x, y)| pos.map(|(a, b)| (x, y) != (a, b) && (x - a).pow(2) + (y - b).pow(2) <= 25))
});

pub(super) fn near(a: u8, b: u8) -> bool {
    NEAR[(a - b'a') as usize][(b - b'a') as usize]
}

// A deletion usually has several neighbours. Store the original code once
// and describe each shortened key by the position of its omitted letter.
#[derive(Default)]
struct Deletions {
    codes: Vec<Rc<str>>,
    buckets: Vec<u32>,
    rows: Vec<(u32, u32)>,
    hash: RandomState,
}

impl Deletions {
    fn index(&mut self) {
        let size = self.codes.iter().map(|s| s.len()).sum::<usize>();
        self.rows.reserve_exact(size);
        self.buckets = vec![u32::MAX; size.next_power_of_two()];
        let mut short = String::with_capacity(MAX_WORD);
        for (word, code) in self.codes.iter().enumerate() {
            for i in 0..code.len() {
                if i > 0 && code.as_bytes()[i] == code.as_bytes()[i - 1] {
                    continue;
                }
                short.clear();
                short.push_str(&code[..i]);
                short.push_str(&code[i + 1..]);
                let bucket = self.hash.hash_one(short.as_str()) as usize & (self.buckets.len() - 1);
                let next = std::mem::replace(&mut self.buckets[bucket], self.rows.len() as u32);
                self.rows
                    .push(((word * MAX_WORD + i).try_into().unwrap(), next));
            }
        }
    }

    fn values(&self, key: &str) -> impl Iterator<Item = &str> {
        let bucket = self.hash.hash_one(key) as usize & (self.buckets.len() - 1);
        let mut cursor = self.buckets[bucket];
        std::iter::from_fn(move || {
            while let Some(&(entry, next)) = self.rows.get(cursor as usize) {
                cursor = next;
                let word = &self.codes[entry as usize / MAX_WORD];
                let i = entry as usize % MAX_WORD;
                if word.len() == key.len() + 1 && word[..i] == key[..i] && word[i + 1..] == key[i..]
                {
                    return Some(word.as_ref());
                }
            }
            None
        })
    }
}

#[derive(Default)]
struct Table {
    cost: HashMap<Rc<str>, f64>,
    deleted: Deletions,
    unfinished: HashSet<String>,
    limit: usize,
}

impl Table {
    fn new(words: HashMap<String, (u32, usize)>) -> Self {
        let mut table = Table {
            cost: HashMap::with_capacity(words.len()),
            ..Table::default()
        };
        for (code, (freq, size)) in words {
            let code: Rc<str> = code.into();
            table.limit = table.limit.max(code.len());
            let log = (freq as f64).ln_1p();
            let cost = if size == 1 {
                for i in 1..code.len() {
                    table.unfinished.insert(code[..i].to_owned());
                }
                3.9 - log.min(13.) * 0.16
            } else {
                table.deleted.codes.push(code.clone());
                3.1 - log.min(12.) * 0.20
            };
            table.cost.insert(code, cost);
        }
        table.deleted.index();
        table
    }

    fn paths(&self, raw: &str, reverse: bool) -> Vec<f64> {
        let n = raw.len();
        let mut costs = vec![INF; n + 1];
        costs[if reverse { n } else { 0 }] = 0.;
        for step in 0..n {
            let i = if reverse { n - step } else { step };
            if costs[i] == INF {
                continue;
            }
            for len in 1..=self.limit.min(n - step) {
                let (from, to, next) = if reverse {
                    (i - len, i, i - len)
                } else {
                    (i, i + len, i + len)
                };
                if let Some(weight) = self.cost.get(&raw[from..to]) {
                    costs[next] = costs[next].min(costs[i] + weight);
                }
            }
        }
        costs
    }

    fn repairs(&self, token: &str, extra: bool, mut offer: impl FnMut(&str, f64)) {
        for key in self.deleted.values(token) {
            offer(
                key,
                if key.starts_with(token) || key.ends_with(token) {
                    1.65
                } else {
                    0.8
                },
            );
        }
        let mut short = String::with_capacity(token.len());
        for (i, ch) in token.bytes().enumerate() {
            short.clear();
            short.push_str(&token[..i]);
            short.push_str(&token[i + 1..]);
            let repeated = i > 0 && ch == token.as_bytes()[i - 1];
            if (repeated || extra && i > 0 && i + 1 < token.len())
                && self.cost.contains_key(short.as_str())
            {
                offer(&short, if repeated { 0.12 } else { 1.35 });
            }
            for key in self.deleted.values(&short) {
                let other = key.as_bytes()[i];
                if near(ch, other) && key[..i] == token[..i] && key[i + 1..] == token[i + 1..] {
                    offer(
                        key,
                        match i {
                            0 => 1.8,
                            1 => 0.95,
                            _ => 0.7,
                        },
                    );
                }
            }
            if i > 0 && ch != token.as_bytes()[i - 1] {
                short.insert(i - 1, ch as char);
                if self.cost.contains_key(short.as_str()) {
                    offer(&short, 0.2);
                }
            }
        }
    }

    fn candidates(
        &self,
        raw: &str,
        left: &[f64],
        right: &[f64],
        ceiling: f64,
    ) -> HashMap<String, f64> {
        let mut result = HashMap::<String, f64>::new();
        for (start, &a) in left.iter().enumerate().filter(|(_, x)| x.is_finite()) {
            for stop in start + 3..=raw.len().min(start + self.limit + 1) {
                let cost = a + right[stop];
                if cost + 0.9 + MIN_GAIN >= ceiling {
                    continue;
                }
                self.repairs(
                    &raw[start..stop],
                    !ceiling.is_finite() && raw.len() >= 11,
                    |word, penalty| {
                        let score = cost + self.cost[word] + penalty;
                        if score + MIN_GAIN < ceiling {
                            let code = raw[..start].to_owned() + word + &raw[stop..];
                            let best = result.entry(code).or_insert(score);
                            *best = best.min(score);
                        }
                    },
                );
            }
        }
        result
    }
}

pub(super) struct Spelling([Table; 2]);

impl Spelling {
    pub fn new(decoder: &mut Decoder) -> Self {
        let mut words: HashMap<String, u32> =
            crate::config::read(&crate::config::data().join("spelling.json")).unwrap_or_default();
        if words.is_empty() {
            words = decoder.lexicon();
        }
        let mut mapping = HashMap::new();
        for a in 'a'..='z' {
            for b in 'a'..='z' {
                let code = format!("{a}{b}");
                if let Some((2, sound)) = decoder.parse(&code, Mode::Double)
                    && sound.bytes().all(|c| c.is_ascii_lowercase())
                {
                    mapping.entry(sound).or_insert(code);
                }
            }
        }
        for (_, code, _) in pinyin::phrases() {
            words.insert(code, 30000);
        }
        let mut by_mode = [HashMap::<String, (u32, usize)>::new(), HashMap::new()];
        for (syllables, freq) in words {
            if freq == 0 || syllables.len() > 64 {
                continue;
            }
            let parts: Vec<_> = syllables.split('\'').collect();
            let Some(double) = parts
                .iter()
                .map(|s| mapping.get(*s).map(String::as_str))
                .collect::<Option<String>>()
            else {
                continue;
            };
            for (target, code) in by_mode.iter_mut().zip([parts.concat(), double]) {
                if code.len() <= MAX_WORD {
                    let best = target.entry(code).or_default();
                    *best = (*best).max((freq, parts.len()));
                }
            }
        }
        Self(by_mode.map(Table::new))
    }

    pub fn suggest(
        &self,
        raw: &str,
        preferred: Mode,
        partial: bool,
        decoder: &mut Decoder,
        mut sentences: Option<&mut Sentences>,
        context: Option<(&Model, &str)>,
    ) -> Option<(Choice, bool, Option<Choice>)> {
        let n = raw.len();
        if !(3..=56).contains(&n)
            || !raw.bytes().all(|b| b.is_ascii_lowercase())
            || n > 16 && raw.bytes().collect::<HashSet<_>>().len() <= 3
            || self.0.iter().any(|t| t.cost.contains_key(raw))
        {
            return None;
        }
        let modes = [Mode::Full, Mode::Double];
        let bias = |i: usize| if modes[i] == preferred { 0. } else { 0.2 };
        let paths = self
            .0
            .each_ref()
            .map(|t| (t.paths(raw, false), t.paths(raw, true)));
        let mut exact = INF;
        let mut candidates = vec![];
        for (i, t) in self.0.iter().enumerate() {
            let left = &paths[i].0;
            let mut base = left[n];
            if base == INF && partial {
                for (j, &score) in left.iter().enumerate() {
                    if score + 0.3 < base && t.unfinished.contains(&raw[j..]) {
                        base = score + 0.3;
                    }
                }
            }
            exact = exact.min(base + bias(i));
        }
        for (i, t) in self.0.iter().enumerate() {
            let (left, right) = &paths[i];
            for (keys, weight) in t.candidates(raw, left, right, exact - bias(i)) {
                candidates.push((weight + bias(i), modes[i], keys));
            }
        }
        candidates.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let mut decode = |decoder: &mut Decoder, keys: String, mode, promote| {
            let ranker = context.filter(|_| promote);
            let (n, hint) = decoder.parse(&keys, mode)?;
            let count = hint.split_whitespace().count();
            if (5..=12).contains(&count)
                && n == keys.len()
                && !hint.split_whitespace().any(pinyin::initial)
                && let Some(s) = &mut sentences
            {
                s.prepare(&keys, mode, &hint);
            }
            let limit = if ranker.is_some() { 6 } else { 1 };
            let mut r = decoder.reading(&keys, mode, limit, true, (n, hint), true)?;
            if !han(&r.choices[0].text) || r.choices[0].text.chars().count() != count {
                return None;
            }
            if let Some((model, prefix)) = ranker {
                model.promote(prefix, &mut r.choices, count);
            }
            let mut first = r.choices[0].clone();
            let mut alternate = None;
            if count >= 5
                && let Some(s) = &mut sentences
            {
                s.combine(&keys, &mut r, false);
                let mut other = r.choices.remove(0);
                if first.text != other.text && super::preserves_markers(&first.text, &other.text) {
                    if ranker.is_none() {
                        std::mem::swap(&mut first, &mut other);
                    }
                    alternate = Some(other);
                }
            }
            for item in std::iter::once(&mut first).chain(&mut alternate) {
                item.corrected.clone_from(&keys);
                item.span = super::Span::All;
            }
            Some((first, promote, alternate))
        };
        if exact > 4. && (9..=32).contains(&n) {
            let mut ceiling = candidates.first().map_or(exact, |c| c.0.min(exact));
            let mut split = None;
            for i in 0..2 {
                for j in 4..=n - 4 {
                    let score = paths[i].0[j] + paths[1 - i].1[j];
                    if score + 2.5 < ceiling && score <= 0.55 * n as f64 {
                        split = Some((i, j));
                        ceiling = score + 2.5;
                    }
                }
            }
            if let Some((i, j)) = split {
                let mut sounds = vec![];
                for (part, mode) in [(&raw[..j], modes[i]), (&raw[j..], modes[1 - i])] {
                    let Some((n, hint)) = decoder.parse(part, mode) else {
                        break;
                    };
                    if n != part.len()
                        || hint.split_whitespace().count() < 2
                        || hint.split_whitespace().any(pinyin::initial)
                    {
                        break;
                    }
                    sounds.push(hint.replace(' ', "'"));
                }
                if sounds.len() == 2 {
                    let promote = context.is_some()
                        && ceiling + 2.0 < exact
                        && ceiling - 2.5 <= 0.45 * n as f64;
                    return decode(decoder, sounds.join("'"), Mode::Full, promote);
                }
            }
        }
        let (score, mode, keys) = candidates.first()?;
        let score = *score;
        if score > 0.95 * n as f64 {
            return None;
        }
        let margin = candidates.get(1).map_or(INF, |c| c.0 - score);
        let mut promote = partial
            && n >= 5
            && !keys.starts_with(raw)
            && score <= 3f64.max(n as f64 * 0.45)
            && margin > 1.;
        if !partial && n >= 12 && exact - score > 4. && score < 0.4 * n as f64 && margin > 2. {
            let i = raw
                .bytes()
                .zip(keys.bytes())
                .take_while(|(a, b)| a == b)
                .count();
            let a = &raw.as_bytes()[i..];
            let b = &keys.as_bytes()[i..];
            promote = match (a, b) {
                ([x, y, rest @ ..], [p, q, tail @ ..]) if x == q && y == p && rest == tail => true,
                ([x, rest @ ..], _) if i > 0 && raw.as_bytes()[i - 1] == *x && rest == b => true,
                _ => false,
            };
        }
        decode(decoder, keys.clone(), *mode, promote)
    }
}

#[test]
fn one_omission_preserves_collisions_and_repeated_letters() {
    let mut index = Deletions {
        codes: ["nihao", "nihaao", "nihhao", "nixhao", "nihaon"]
            .map(Rc::from)
            .into(),
        ..Default::default()
    };
    index.index();
    let mut values = index.values("nihao").collect::<Vec<_>>();
    values.sort_unstable();
    assert_eq!(values, ["nihaao", "nihaon", "nihhao", "nixhao"]);
    assert_eq!(index.values("nhao").collect::<Vec<_>>(), ["nihao"]);
    assert_eq!(index.values("nhaoX").count(), 0);
}

#[test]
fn an_extra_letter_must_be_inside_a_word_and_opted_in() {
    let table = Table::new(HashMap::from([("dianhua".into(), (500, 2))]));
    let offers = |token, extra| {
        let mut found = false;
        table.repairs(token, extra, |word, _| found |= word == "dianhua");
        found
    };
    assert!(offers("diankhua", true));
    assert!(!offers("diankhua", false));
    assert!(!offers("dianhuak", true));
    assert!(!offers("kdianhua", true));
    assert!(offers("dianhhua", false));
}
