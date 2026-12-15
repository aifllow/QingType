use super::{Arc, Linear, MAX_FRAMES, anchor, blocked, finite, sigmoid, silu, valid};
use qingyan::text::{protected_english, sensitive};
use regex::Regex;
use serde::{Deserialize, Serialize};
use similar::{Algorithm, DiffTag, capture_diff_slices, get_diff_ratio};
use std::{
    collections::HashSet,
    fs::File,
    io::{self, BufRead, Write},
    ops::Range,
    sync::LazyLock,
    time::Instant,
};

type Error = Box<dyn std::error::Error>;
pub(super) type Node = (String, u32, u32, f32, Vec<f32>);
const DIM: usize = 45;
const HIDDEN: usize = 24;
const SPELLING: usize = 4;
const SUPPORT: &[usize] = &[
    1, 2, 3, 9, 10, 11, 15, 16, 20, 21, 30, 31, 32, 41, 42, 51, 52, 53, 106, 107, 108, 109,
];

static TOKENS: LazyLock<Regex> = LazyLock::new(|| Regex::new("[㐀-鿿0-9]|[a-zA-Z]+").unwrap());
static LITERAL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?ix)[.?][a-z]|[^a-z㐀-鿿，。！？、,.!?\x20]|代码|代号|名|叫|外号|联系人|品牌|应用|软件|产品|抬头
    |拼[写法的成音]|读[音作法]|[照原]写|写[得的成法为作下]|[几这个]字|字母|字面|仅写|字符|原样|保留|输入|[别不]改|改[成为]|识别[成为错]
    |不(?:是|要|许|能|用)\s*[a-z]|单位|参数|变量|[这几个]词|字段|命令|分支|标识|缩写|终端|地址|路径|函数|用法|网[址站]|运行|执行
    |(?:^|[^a-z])(?:id|login|account|user(?:name)?|branch|file|run|cmd|command)(?:[^a-z]|$)").unwrap()
});

const RESERVED: &[&str] = &[
    "nothing", "nobody", "nowhere", "neither", "nor", "dont", "isnt", "cant", "could", "must",
    "may", "should", "would", "can", "yes", "might", "will", "now",
];
fn editable(w: &str) -> bool {
    w.len() <= 32 && w.bytes().all(|c| c.is_ascii_lowercase()) && !protected_english(w, RESERVED)
}

const WORD_COST: f32 = 0.14;
const SUPPORT_BONUS: f32 = 0.08;

fn step(arcs: &[Arc], scores: &[f32], blocked: &[bool], i: usize) -> (usize, f32) {
    let a = &arcs[i];
    let previous = arcs[..i].partition_point(|b| b.2 < a.1);
    let weight = if anchor(&a.0) {
        1.0
    } else if blocked[i] {
        f32::NEG_INFINITY
    } else {
        scores[i] - WORD_COST
    };
    (previous, weight)
}

// Each cell ends at an arc prefix and a draft prefix. A match consumes one token once.
fn joint(arcs: &[Arc], scores: &[f32], draft: &[String]) -> Vec<usize> {
    let blocked = blocked(arcs);
    let cols = draft.len() + 1;
    let size = cols * (arcs.len() + 1);
    let mut best = vec![0.0; size];
    let mut back = vec![(0, false); size];
    for (i, a) in arcs.iter().enumerate() {
        let (previous, weight) = step(arcs, scores, &blocked, i);
        for j in 0..cols {
            let u = (i + 1) * cols + j;
            best[u] = best[u - cols];
            back[u] = (u - cols, false);
            if j > 0 && best[u - 1] > best[u] {
                best[u] = best[u - 1];
                back[u] = (u - 1, false);
            }
            let k = previous * cols + j;
            if best[k] + weight > best[u] {
                best[u] = best[k] + weight;
                back[u] = (k, true);
            }
            if j > 0 && draft[j - 1] == a.0 && best[k - 1] + weight + SUPPORT_BONUS > best[u] {
                best[u] = best[k - 1] + weight + SUPPORT_BONUS;
                back[u] = (k - 1, true);
            }
        }
    }
    let mut out = vec![];
    let mut v = size - 1;
    while v >= cols {
        let (prev, take) = back[v];
        if take {
            out.push(v / cols - 1)
        }
        v = prev
    }
    out.reverse();
    out
}

#[derive(Serialize)]
pub(super) struct Reading<'a>(pub Vec<&'a str>, pub f32, #[serde(skip)] pub Vec<usize>);

// Deduplicate by word sequence, retaining the winning frames for each occurrence.
fn nbest<'a>(arcs: &'a [Arc], scores: &[f32], draft: &[String]) -> Vec<Reading<'a>> {
    const LIMIT: usize = 32;
    let mask = blocked(arcs);
    let transitions: Vec<_> = (0..arcs.len())
        .map(|i| step(arcs, scores, &mask, i))
        .collect();
    let mut prefixes = std::collections::HashMap::new();
    let mut prev = vec![vec![(0_usize, 0_f32, [0_u64; 3])]; arcs.len() + 1];
    let mut row = prev.clone();
    let mut options = Vec::with_capacity(4 * LIMIT);
    let mut seen = vec![0usize];
    let mut epoch = 0;
    let tokens = draft.iter().filter(|&w| arcs.iter().any(|a| &a.0 == w));
    for token in std::iter::once(None).chain(tokens.map(Some)) {
        for (i, a) in arcs.iter().enumerate() {
            let (start, w) = transitions[i];
            let matches = token == Some(&a.0);
            let fixed = anchor(&a.0);
            if !w.is_finite() || (fixed && token.is_none()) {
                let (left, right) = row.split_at_mut(i + 1);
                right[0].clone_from(&left[i]);
                if fixed {
                    for item in &mut right[0] {
                        item.1 += w;
                    }
                }
                continue;
            }
            options.clear();
            if !fixed {
                options.extend_from_slice(&row[i]);
            }
            if token.is_some() {
                options.extend_from_slice(&prev[i + 1]);
            }
            let mut extend = |source: &[(usize, f32, [u64; 3])], bonus: f32| {
                for &(id, value, mut frames) in source {
                    let prefix = if fixed {
                        id
                    } else {
                        frames[i / 64] |= 1_u64 << (i % 64);
                        *prefixes.entry((id, a.0.as_str())).or_insert_with(|| {
                            seen.push(0);
                            seen.len() - 1
                        })
                    };
                    options.push((prefix, value + w + bonus, frames));
                }
            };
            extend(&row[start], 0.);
            if matches {
                extend(&prev[start], SUPPORT_BONUS);
            }
            options.sort_by(|a, b| b.1.total_cmp(&a.1));
            epoch += 1;
            let next = &mut row[i + 1];
            next.clear();
            for &item in &options {
                if seen[item.0] != epoch {
                    seen[item.0] = epoch;
                    next.push(item);
                    if next.len() == LIMIT {
                        break;
                    }
                }
            }
        }
        std::mem::swap(&mut prev, &mut row);
    }
    prev.pop()
        .unwrap()
        .into_iter()
        .map(|(_, p, frames)| {
            let ids: Vec<_> = (0..arcs.len())
                .filter(|&i| frames[i / 64] >> (i % 64) & 1 != 0)
                .collect();
            Reading(ids.iter().map(|&i| arcs[i].0.as_str()).collect(), p, ids)
        })
        .collect()
}
#[derive(Deserialize)]
struct Judge {
    mean: Vec<f32>,
    std: Vec<f32>,
    up: Linear,
    down: Linear,
}

impl Judge {
    fn valid(&self) -> bool {
        self.mean.len() == DIM
            && self.std.len() == DIM
            && finite(&self.mean)
            && self.std.iter().all(|v| v.is_finite() && *v >= 0.01)
            && self.up.fits(DIM, HIDDEN)
            && self.down.fits(HIDDEN, 3)
    }
    fn utility(&self, x: &[f32]) -> f32 {
        let z: [f32; DIM] =
            std::array::from_fn(|i| ((x[i] - self.mean[i]) / self.std[i]).clamp(-5., 5.));
        let hidden = self.up.apply::<HIDDEN>(&z).map(silu);
        let [gain, extra, damage] = self.down.apply::<3>(&hidden).map(sigmoid);
        gain - 0.8 * extra - 2.2 * damage
    }
}

#[derive(Serialize)]
struct Edit {
    span: Range<usize>,
    frames: Range<u32>,
    new: String,
    x: Vec<f32>,
}

struct Draft<'a> {
    text: &'a str,
    tokens: Vec<regex::Match<'a>>,
    lower: Vec<String>,
    arcs: &'a [Arc],
    scores: &'a [f32],
}

fn flag(x: bool) -> f32 {
    u8::from(x) as f32
}

impl Draft<'_> {
    fn render(&self, path: &Reading<'_>) -> String {
        self.render_if(path, |_, _| true)
    }

    fn consensus(&self, paths: &[Reading<'_>], lex: &Dictionary) -> String {
        let mut mass = vec![0.; self.arcs.len()];
        let mut total = 0.;
        for Reading(_, score, ids) in paths {
            let weight = ((score - paths[0].1) * 6.).exp();
            total += weight;
            for &i in ids {
                mass[i] += weight;
            }
        }
        self.render_if(&paths[0], |range, ids| {
            if range.len() != 1 || ids.len() > 2 || self.span(range.clone(), &[]).is_none() {
                return false;
            }
            let old = &self.lower[range.start];
            if old.len() < 2
                || lex.protected.contains(old)
                || self.lower.iter().filter(|w| *w == old).count() > 1
            {
                return false;
            }
            let mut replacement = String::new();
            for &id in ids {
                let Arc(word, l, r, _) = &self.arcs[id];
                if !lex.words.contains(word) || word.len() < 2 || mass[id] < 0.72 * total {
                    return false;
                }
                let rival = self
                    .arcs
                    .iter()
                    .enumerate()
                    .filter(|(_, a)| a.0 != *word && a.1 <= *r && *l <= a.2)
                    .map(|(i, _)| self.scores[i])
                    .fold(0., f32::max);
                if self.scores[id] < 0.52 || self.scores[id] < rival + 0.18 {
                    return false;
                }
                replacement.push_str(word);
            }
            let diff =
                capture_diff_slices(Algorithm::Myers, old.as_bytes(), replacement.as_bytes());
            let similarity = get_diff_ratio(&diff, old.len(), replacement.len());
            similarity >= 0.55 && (old.len() >= 4 || replacement.starts_with(old))
        })
    }

    fn local(&self, paths: &[Reading<'_>], lex: &Dictionary) -> String {
        if sensitive(self.text)
            || LITERAL.is_match(self.text)
            || !self.text.contains(|c: char| c.is_ascii_lowercase())
        {
            return self.text.to_owned();
        }
        struct Vote {
            span: Range<usize>,
            time: Range<u32>,
            word: String,
            mass: f32,
        }
        let anchors: Vec<_> = self
            .arcs
            .iter()
            .enumerate()
            .filter_map(|(i, a)| anchor(&a.0).then_some(i))
            .collect();
        let source: Vec<_> = self.lower.iter().map(String::as_str).collect();
        let mut votes: Vec<Vote> = vec![];
        let mut total = 0.;
        for Reading(_, score, ids) in paths {
            let weight = ((score - paths[0].1) * 6.).exp();
            total += weight;
            let mut path = ids.clone();
            path.extend_from_slice(&anchors);
            path.sort_unstable();
            let words: Vec<_> = path.iter().map(|&i| self.arcs[i].0.as_str()).collect();
            for op in capture_diff_slices(Algorithm::Myers, &source, &words) {
                let (tag, from, to) = op.as_tag_tuple();
                if tag != DiffTag::Replace
                    || from.len() > 2
                    || to.len() > 2
                    || to.len() < from.len()
                {
                    continue;
                }
                let old = &source[from.clone()];
                let new = &words[to.clone()];
                if old
                    .iter()
                    .any(|w| w.len() < 2 || lex.protected.contains(*w))
                    || new
                        .iter()
                        .any(|w| w.len() < 2 || !editable(w) || !lex.words.contains(*w))
                    || path[to.clone()].iter().any(|&i| self.scores[i] < 0.50)
                {
                    continue;
                }
                let Some(span) = self.span(from, new) else {
                    continue;
                };
                let (a, b) = (old.concat(), new.concat());
                let diff = capture_diff_slices(Algorithm::Myers, a.as_bytes(), b.as_bytes());
                if get_diff_ratio(&diff, a.len(), b.len()) < 0.60
                    || a.len() < 4 && !b.starts_with(&a)
                {
                    continue;
                }
                let time = self.arcs[path[to.start]].1..self.arcs[path[to.end - 1]].2 + 1;
                let word = new.join(" ");
                // Keep the intersection so a chain of overlapping words cannot connect two occurrences.
                if let Some(v) = votes.iter_mut().find(|v| {
                    v.span == span
                        && v.word == word
                        && v.time.start < time.end
                        && time.start < v.time.end
                }) {
                    v.mass += weight;
                    v.time = v.time.start.max(time.start)..v.time.end.min(time.end);
                } else {
                    votes.push(Vote {
                        span,
                        time,
                        word,
                        mass: weight,
                    });
                }
            }
        }
        let mut out = self.text.to_owned();
        // A wrong edit costs twice as much as missing the same repair.
        votes.retain(|v| v.mass > 2. * (total - v.mass));
        votes.sort_by_key(|v| v.span.start);
        for v in votes.into_iter().rev() {
            out.replace_range(v.span, &v.word);
        }
        out
    }

    fn render_if(
        &self,
        path: &Reading<'_>,
        accept: impl Fn(Range<usize>, &[usize]) -> bool,
    ) -> String {
        if self.text.is_empty() || sensitive(self.text) || LITERAL.is_match(self.text) {
            return self.text.to_owned();
        }
        let mut ids = path.2.clone();
        ids.extend(
            self.arcs
                .iter()
                .enumerate()
                .filter_map(|(i, a)| anchor(&a.0).then_some(i)),
        );
        ids.sort_unstable();
        let words: Vec<_> = ids.iter().map(|&i| self.arcs[i].0.as_str()).collect();
        let source: Vec<_> = self.lower.iter().map(String::as_str).collect();
        let mut result = self.text.to_owned();
        for op in capture_diff_slices(Algorithm::Myers, &source, &words)
            .into_iter()
            .rev()
        {
            let (tag, from, to) = op.as_tag_tuple();
            if tag == DiffTag::Equal || to.is_empty() {
                continue;
            }
            let new = &words[to.clone()];
            let old = &self.tokens[from.clone()];
            if new.len() < old.len()
                || new.iter().any(|w| !editable(w))
                || old.iter().any(|m| !editable(m.as_str()))
                || !accept(from.clone(), &ids[to])
            {
                continue;
            }
            if old.is_empty() {
                let left = from.start.checked_sub(1).and_then(|i| self.tokens.get(i));
                let right = self.tokens.get(from.start);
                let left_end = left.map_or(0, |m| m.end());
                let right_start = right.map_or(self.text.len(), |m| m.start());
                if !self.text[left_end..right_start].trim().is_empty()
                    || [left, right].into_iter().flatten().any(|m| {
                        let w = m.as_str();
                        "不没别无未勿禁否零一二三四五六七八九十百千万亿两第幺号".contains(w)
                            || protected_english(&w.to_ascii_lowercase(), RESERVED)
                    })
                {
                    continue;
                }
                let mut part = new.join(" ");
                if left.is_some() {
                    part.insert(0, ' ');
                }
                if right.is_some() && left_end == right_start {
                    part.push(' ');
                }
                result.insert_str(left_end, &part);
            } else {
                for (i, m) in old.iter().enumerate().rev() {
                    let stop = if i + 1 == old.len() { new.len() } else { i + 1 };
                    result.replace_range(m.range(), &new[i..stop].join(" "));
                }
            }
        }
        result
    }

    fn span(&self, range: Range<usize>, after: &[&str]) -> Option<Range<usize>> {
        let unique = |s: &str| self.lower.iter().filter(|t| *t == s).count() == 1;
        let left = range.start.checked_sub(1).and_then(|i| self.tokens.get(i));
        let right = self.tokens.get(range.end);
        if [left, right].into_iter().flatten().any(|m| {
            let w = m.as_str();
            "不没别无未勿禁否零一二三四五六七八九十百千万亿两第幺号个".contains(w)
                || protected_english(&w.to_ascii_lowercase(), RESERVED)
        }) {
            return None;
        }
        if range.is_empty() {
            let (a, b) = (left?, right?);
            if after.len() != 1 || !self.text[a.end()..b.start()].trim().is_empty() {
                return None;
            }
            for word in [a.as_str(), b.as_str()] {
                if !editable(word)
                    || !unique(word)
                    || word.len() < 2
                    || word.contains(after[0])
                    || after[0].contains(word)
                {
                    return None;
                }
            }
            return Some(a.end()..a.end());
        }
        let old = &self.tokens[range];
        if old
            .iter()
            .any(|m| !editable(m.as_str()) || !unique(m.as_str()))
        {
            return None;
        }
        let span = old.first()?.start()..old.last()?.end();
        self.text[span.clone()]
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b == b' ')
            .then_some(span)
    }

    fn edits(&self, known: &HashSet<String>) -> Vec<Edit> {
        if self.text.is_empty()
            || sensitive(self.text)
            || LITERAL.is_match(self.text)
            || !self.text.contains(|c: char| c.is_ascii_alphabetic())
        {
            return vec![];
        }
        let chosen = joint(self.arcs, self.scores, &self.lower);
        let mut edits = vec![];
        self.collect(&chosen, known, None, &mut edits);
        for (i, guarded) in blocked(self.arcs).into_iter().enumerate() {
            if guarded || chosen.contains(&i) {
                continue;
            }
            let a = &self.arcs[i];
            let mut path = chosen.clone();
            let lo = path.partition_point(|&k| self.arcs[k].2 < a.1);
            let hi = path.partition_point(|&k| self.arcs[k].1 <= a.2);
            path.splice(lo..hi, [i]);
            self.collect(&path, known, Some(i), &mut edits);
        }
        edits
    }

    fn collect(
        &self,
        chosen: &[usize],
        known: &HashSet<String>,
        required: Option<usize>,
        edits: &mut Vec<Edit>,
    ) {
        let seq: Vec<_> = chosen.iter().map(|&i| self.arcs[i].0.clone()).collect();
        for op in capture_diff_slices(Algorithm::Myers, &self.lower, &seq) {
            let (tag, source, target) = op.as_tag_tuple();
            if tag == DiffTag::Equal || target.is_empty() || target.len() > 2 || source.len() > 2 {
                continue;
            }
            let ids = &chosen[target.clone()];
            if required.is_some_and(|i| !ids.contains(&i)) {
                continue;
            }
            let frames = self.arcs[ids[0]].1..self.arcs[ids[ids.len() - 1]].2 + 1;
            let terms = &seq[target.clone()];
            if terms
                .iter()
                .any(|s| s.len() < 2 || !editable(s) || self.lower.contains(s))
                || terms.first() == terms.get(1)
            {
                continue;
            }
            let after: Vec<_> = terms.iter().map(String::as_str).collect();
            let Some(span) = self.span(source.clone(), &after) else {
                continue;
            };
            let before: Vec<_> = self.lower[source.clone()]
                .iter()
                .map(String::as_str)
                .collect();
            let x = self.features(&before, &after, ids, source, known);
            let mut new = after.join(" ");
            if span.is_empty() {
                new.insert(0, ' ');
            }
            if finite(&x) {
                edits.push(Edit {
                    span,
                    frames,
                    new,
                    x,
                });
            }
        }
    }

    fn features(
        &self,
        before: &[&str],
        after: &[&str],
        ids: &[usize],
        range: Range<usize>,
        known: &HashSet<String>,
    ) -> Vec<f32> {
        let (src, dst) = (before.concat(), after.concat());
        let diff = capture_diff_slices(Algorithm::Myers, src.as_bytes(), dst.as_bytes());
        let (l, r) = (self.arcs[ids[0]].1, self.arcs[ids[ids.len() - 1]].2);
        let mut rival = 0_f32;
        let mut original = 0_f32;
        for (i, a) in self.arcs.iter().enumerate() {
            if a.1 <= r && l <= a.2 && !anchor(&a.0) {
                if before.contains(&a.0.as_str()) {
                    original = original.max(self.scores[i]);
                }
                if !ids.contains(&i) {
                    rival = rival.max(self.scores[i]);
                }
            }
        }
        let low = ids.iter().map(|&i| self.scores[i]).fold(1., f32::min);
        let mean = ids.iter().map(|&i| self.scores[i]).sum::<f32>() / ids.len() as f32;
        let english = |i: usize| self.lower.get(i).is_some_and(|w| w.is_ascii());
        let mut x = vec![
            before.len() as f32,
            after.len() as f32,
            src.len() as f32,
            dst.len() as f32,
            get_diff_ratio(&diff, src.len(), dst.len()),
            flag(before.iter().all(|s| known.contains(*s))),
            flag(after.iter().all(|s| known.contains(*s))),
            flag(src.starts_with(&dst)),
            flag(!src.is_empty() && dst.starts_with(&src)),
            flag(src.ends_with(&dst)),
            flag(src.as_bytes().first() == dst.as_bytes().first()),
            flag(src.as_bytes().last() == dst.as_bytes().last()),
            flag(range.start > 0 && english(range.start - 1)),
            flag(english(range.end)),
            flag(range.start == 0),
            flag(range.end == self.lower.len()),
            original,
            rival,
            low,
            mean,
            low - rival,
            (r - l) as f32,
            flag(src == dst),
        ];
        x.extend(
            SUPPORT
                .iter()
                .map(|&k| ids.iter().map(|&i| self.arcs[i].3[k]).sum::<f32>() / ids.len() as f32),
        );
        x
    }
}

fn fragment(w: &str, protected: &HashSet<String>) -> bool {
    w.len() >= 4 && w.contains(['a', 'e', 'i', 'o', 'u']) && !protected.contains(w)
}

fn utility(
    text: &str,
    e: &Edit,
    known: &HashSet<String>,
    protected: &HashSet<String>,
    judges: &[Judge],
) -> Option<f32> {
    let old = &text[e.span.clone()];
    let new = e.new.trim();
    if e.x[SPELLING] < 0.60
        || !new.split_whitespace().all(|w| known.contains(w))
        || !old.split_whitespace().all(|w| fragment(w, protected))
        || new.split_whitespace().count() > old.split_whitespace().count()
    {
        return None;
    }
    let score = judges.iter().map(|j| j.utility(&e.x)).sum::<f32>() / judges.len() as f32;
    score.is_finite().then_some(score)
}

fn conflicts(a: &Edit, b: &Edit) -> bool {
    let before = |a: &Edit, b: &Edit| a.span.end < b.span.start && a.frames.end <= b.frames.start;
    !before(a, b) && !before(b, a)
}

fn finish(
    mut text: String,
    edits: Vec<Edit>,
    known: &HashSet<String>,
    protected: &HashSet<String>,
    judges: &[Judge],
) -> String {
    let mut ranked: Vec<_> = edits
        .into_iter()
        .filter_map(|e| utility(&text, &e, known, protected, judges).map(|p| (p, e)))
        .collect();
    ranked.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut selected: Vec<&Edit> = Vec::new();
    for (i, (score, edit)) in ranked.iter().enumerate() {
        if *score <= 0.8 {
            break;
        }
        if selected.iter().any(|e| conflicts(e, edit)) {
            continue;
        }
        let rival = ranked.iter().enumerate().any(|(j, (p, e))| {
            i != j
                && p + 0.15 >= *score
                && conflicts(e, edit)
                && (edit.span != e.span || edit.new != e.new)
        });
        if !rival {
            selected.push(edit);
        }
    }
    selected.sort_by_key(|e| e.span.start);
    for e in selected.into_iter().rev() {
        text.replace_range(e.span.clone(), &e.new);
    }
    text
}

fn unpack(nodes: Vec<Node>) -> Result<(Vec<Arc>, Vec<f32>), Error> {
    let (arcs, scores): (Vec<_>, Vec<_>) = nodes
        .into_iter()
        .map(|(w, l, r, p, x)| (Arc(w, l, r, x), p))
        .unzip();
    let mut counts = [0; MAX_FRAMES];
    if !valid(&arcs)
        || scores.iter().any(|p| !(0.0..=1.0).contains(p))
        || arcs.iter().any(|a| {
            if a.2 as usize >= MAX_FRAMES {
                return true;
            }
            let count = &mut counts[a.1 as usize];
            *count += usize::from(!anchor(&a.0));
            *count > 2
        })
    {
        return Err("候选图的帧、数量或分数无效".into());
    }
    Ok((arcs, scores))
}

#[derive(Default)]
pub(super) struct Dictionary {
    words: HashSet<String>,
    protected: HashSet<String>,
}
impl Dictionary {
    fn new(words: HashSet<String>) -> Self {
        let protected = words.iter().map(|s| s.to_ascii_lowercase()).collect();
        Self { words, protected }
    }
}

pub(super) fn dictionary() -> Result<Dictionary, Error> {
    let known: HashSet<_> = std::fs::read_to_string("/usr/share/dict/american-english")?
        .lines()
        .map(str::to_owned)
        .collect();
    if known.is_empty() {
        return Err("英文词表为空".into());
    }
    Ok(Dictionary::new(known))
}

impl<'a> Draft<'a> {
    fn new(text: &'a str, arcs: &'a [Arc], scores: &'a [f32]) -> Self {
        let tokens: Vec<_> = TOKENS.find_iter(text).collect();
        let lower = tokens
            .iter()
            .map(|v| v.as_str().to_ascii_lowercase())
            .collect();
        Self {
            text,
            tokens,
            lower,
            arcs,
            scores,
        }
    }
}

pub(super) fn compose(
    text: &str,
    nodes: Vec<Node>,
    known: &Dictionary,
    local: bool,
) -> Result<String, Error> {
    if text.len() > 2048 {
        return Err("原稿过长".into());
    }
    let (arcs, scores) = unpack(nodes)?;
    let draft = Draft::new(text, &arcs, &scores);
    let paths = nbest(&arcs, &scores, &draft.lower);
    Ok(if local {
        draft.local(&paths, known)
    } else {
        draft.consensus(&paths, known)
    })
}

pub(super) fn run(mode: &str, mut args: impl Iterator<Item = String>) -> Result<(), Error> {
    let mut drafts = io::BufReader::new(File::open(args.next().ok_or("缺少原稿")?)?).lines();
    let choice = if matches!(mode, "--matrix" | "--choose") {
        Some(super::choice::Choice::load(
            args.next().ok_or("缺少语境表或选路模型")?,
            mode == "--choose",
        )?)
    } else {
        None
    };
    let mut judges = vec![];
    let mut known = Dictionary::default();
    if mode == "--finish" {
        judges = serde_json::from_reader::<_, Vec<Judge>>(io::BufReader::new(File::open(
            args.next().ok_or("缺少成稿模型")?,
        )?))?;
        if judges.len() != 3 || judges.iter().any(|j| !j.valid()) {
            return Err("成稿模型无效".into());
        }
    }
    if matches!(mode, "--features" | "--finish" | "--consensus" | "--local") {
        known = dictionary()?;
    }
    if args.next().is_some() {
        return Err("多余参数".into());
    }

    let mut out = io::BufWriter::new(io::stdout().lock());
    let mut seen = HashSet::new();
    for line in io::stdin().lock().lines() {
        let (id, nodes): (String, Vec<Node>) = serde_json::from_str(&line?)?;
        let (key, text): (String, String) =
            serde_json::from_str(&drafts.next().ok_or("缺少对应原稿")??)?;
        let (arcs, scores) = unpack(nodes)?;
        if !seen.insert(id.clone()) {
            return Err("选路记录编号重复".into());
        }
        if id != key || id.trim().is_empty() || text.len() > 2048 {
            return Err("原稿编号不一致或内容过长".into());
        }
        let start = Instant::now();
        let draft = Draft::new(&text, &arcs, &scores);
        if matches!(mode, "--consensus" | "--local") {
            let paths = nbest(&arcs, &scores, &draft.lower);
            let text = if mode == "--local" {
                draft.local(&paths, &known)
            } else {
                draft.consensus(&paths, &known)
            };
            serde_json::to_writer(&mut out, &(id, text))?;
        } else if mode == "--sentences" {
            let paths = nbest(&arcs, &scores, &draft.lower);
            let rows: Vec<_> = paths.iter().map(|p| (draft.render(p), p.1, &p.2)).collect();
            serde_json::to_writer(&mut out, &(id, rows))?;
        } else if let Some(model) = &choice {
            let paths = nbest(&arcs, &scores, &draft.lower);
            let rows = model.features(&arcs, &scores, &text, &draft.lower, &paths);
            if rows.iter().any(|x| !finite(x)) {
                return Err("选路特征无效".into());
            }
            if mode == "--matrix" {
                serde_json::to_writer(&mut out, &(id, paths, rows))?;
            } else {
                let i = model.select(&rows)?;
                serde_json::to_writer(&mut out, &(id, &paths[i].0, i))?;
            }
        } else if mode == "--nbest" {
            let paths = nbest(&arcs, &scores, &draft.lower);
            serde_json::to_writer(&mut out, &(id, paths))?;
        } else if mode == "--align" {
            let indices = joint(&arcs, &scores, &draft.lower);
            let path: Vec<_> = indices
                .iter()
                .map(|&i| (&arcs[i].0, arcs[i].1, arcs[i].2, scores[i]))
                .collect();
            serde_json::to_writer(&mut out, &(id, path, start.elapsed().as_micros(), [0u8; 0]))?;
        } else {
            let edits = draft.edits(&known.words);
            if mode == "--features" {
                serde_json::to_writer(&mut out, &(id, edits))?;
            } else {
                let output = finish(text, edits, &known.words, &known.protected, &judges);
                serde_json::to_writer(&mut out, &(id, output))?;
            }
        }
        writeln!(out)?;
        out.flush()?;
    }
    if drafts.next().is_some() {
        return Err("多余原稿".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        super::{FEATURES, tests::arc},
        *,
    };

    #[test]
    fn a_draft_word_can_support_only_one_non_overlapping_arc() {
        let arcs = [arc("go", 1, 1), arc("no", 1, 1), arc("go", 3, 3)];
        let path = joint(&arcs, &[0.09, 0.12, 0.09], &["go".into()]);
        assert_eq!(path, [0]);
        let path = joint(&arcs, &[0.22, 0.21, 0.14], &["no".into()]);
        assert_eq!(path, [1]);
    }

    #[test]
    fn draft_support_cannot_overwrite_han_or_digits() {
        let arcs = [
            arc("不", 0, 0),
            arc("on", 1, 1),
            arc("one", 2, 3),
            arc("1", 4, 4),
        ];
        let path = joint(&arcs, &[0., 1., 1., 0.], &["on".into(), "one".into()]);
        assert_eq!(path, [0, 3]);
    }

    #[test]
    fn alternate_timings_count_once_and_repetitions_need_two_spans() {
        let arcs = [
            arc("go", 0, 0),
            arc("go", 0, 1),
            arc("go", 2, 2),
            arc("好", 3, 3),
            arc("go", 5, 5),
        ];
        let scores = [0.7, 0.8, 1., 1., 0.10];
        let draft = ["go".into(), "好".into(), "go".into()];
        let paths = nbest(&arcs, &scores, &draft);
        assert_eq!(paths.len(), 3);
        assert_eq!(paths[0].0, ["go", "go"]);
        assert_eq!(paths[0].2, [1, 4]);
        assert!((paths[0].1 - (0.66 + 1.0 - 0.04 + 3. * SUPPORT_BONUS)).abs() < 1e-5);
        assert_eq!(paths[1].0, ["go"]);
        assert!(paths[2].0.is_empty());
        assert_eq!(joint(&arcs, &scores, &draft), [1, 3, 4]);
    }

    #[test]
    fn a_later_word_must_not_cancel_earlier_anchor_support() {
        let a = [arc("go", 0, 0), arc("好", 3, 3)];
        let paths = nbest(&a, &[0.8, 1.], &["go".into(), "好".into(), "go".into()]);
        assert!((paths[0].1 - (0.66 + 1.0 + 2. * SUPPORT_BONUS)).abs() < 1e-5);
    }

    #[test]
    fn consensus_requires_local_support_and_protects_real_words() {
        let lex = Dictionary::new(
            ["Tom", "tomato", "red", "redwood", "python"]
                .into_iter()
                .map(str::to_owned)
                .collect(),
        );
        let check = |text: &str, word: &str, weight: f32| {
            let arcs = [arc(word, 0, 1)];
            let scores = [0.96];
            let paths = [
                Reading(vec![word], 1., vec![0]),
                Reading(vec![], weight, vec![]),
            ];
            Draft::new(text, &arcs, &scores).consensus(&paths, &lex)
        };
        assert_eq!(check("pythn", "python", 0.), "python");
        assert_eq!(check("pythn", "python", 0.99), "pythn");
        for (text, word) in [
            ("tom", "tomato"),
            ("red", "redwood"),
            ("PyThn", "python"),
            ("pythn pythn", "python"),
            ("不", "python"),
        ] {
            assert_eq!(check(text, word, 0.), text);
        }
    }

    #[test]
    fn nearby_negations_and_counts_survive_both_decoders() {
        let lex = Dictionary::new(HashSet::from(["python".to_owned()]));
        for token in ["不", "not", "one", "十", "3"] {
            let arcs = [arc(token, 0, 0), arc("python", 3, 4)];
            let scores = [1., 0.99];
            let text = format!("{token} pythn");
            let draft = Draft::new(&text, &arcs, &scores);
            let paths = nbest(&arcs, &scores, &draft.lower);
            assert_eq!(draft.consensus(&paths, &lex), text);
            assert_eq!(draft.local(&paths, &lex), text);
        }
    }

    #[test]
    fn rendering_a_missing_english_word_preserves_the_surrounding_text() {
        let arcs = [arc("用", 0, 0), arc("python", 2, 2), arc("写", 4, 4)];
        let render = |text: &str| {
            let tokens: Vec<_> = TOKENS.find_iter(text).collect();
            let lower = tokens
                .iter()
                .map(|w| w.as_str().to_ascii_lowercase())
                .collect();
            Draft {
                text,
                tokens,
                lower,
                arcs: &arcs,
                scores: &[1., 0.98, 1.],
            }
            .render(&Reading(vec!["python"], 1., vec![1]))
        };
        assert_eq!(render("用写。"), "用 python 写。");
        assert_eq!(render("用 pyton 写。"), "用 python 写。");
        for text in [
            "用今天不写。",
            "用今天 pyton 写。",
            "写。",
            "用 PyTorch 写。",
            "用 2 写。",
            "用 no 写。",
            "用 a.b 写。",
            "用「原样」写。",
        ] {
            assert_eq!(render(text), text);
        }
    }

    #[test]
    fn local_decisions_need_overlapping_time_and_preserve_literal_context() {
        let lex = Dictionary::new(
            ["python", "today", "privacy"]
                .into_iter()
                .map(String::from)
                .collect(),
        );
        let test = |s: &str, start, other| {
            let arcs = [
                arc("python", 1, 3),
                arc("python", start, 5),
                arc("和", 6, 6),
                arc("privacy", 8, 9),
            ];
            let paths = [
                Reading(vec!["python"], 1., vec![0]),
                Reading(vec!["python", "privacy"], 0.98, vec![1, 3]),
                Reading(vec![], other, vec![]),
            ];
            Draft::new(s, &arcs, &[0.91, 0.86, 1., 0.87]).local(&paths, &lex)
        };
        assert_eq!(test("pythn 和 privcy", 2, 0.), "python 和 privcy");
        assert_eq!(test("pythn 和 privcy", 4, 0.), "pythn 和 privcy");
        assert_eq!(test("pythn 和 privcy", 2, 1.), "pythn 和 privcy");
        for text in [
            "变量 pythn 和 privcy",
            "Pythn 和 privcy",
            "pythn 和 privcy.io",
            "不 pythn 和 privcy",
        ] {
            assert_eq!(test(text, 2, 0.), text);
        }
    }

    #[test]
    fn rejects_invalid_graphs() {
        let node = |w: &str, end: u32, p| (w.to_owned(), 1, end, p, vec![0.; FEATURES]);
        let a = node("it", 1, 0.3);
        assert!(unpack(vec![a.clone(), node("in", 1, 0.4), node("is", 2, 0.5)]).is_err());
        assert!(unpack(vec![a.clone(), a]).is_err());
        assert!(unpack(vec![node("in", MAX_FRAMES as u32, 0.4)]).is_err());
        assert!(unpack(vec![node("in", 1, f32::NAN)]).is_err());
    }

    #[test]
    fn rival_arcs_reach_the_judge_but_protected_contexts_do_not() {
        let arcs = [arc("street", 1, 1), arc("stress", 1, 2)];
        let known = HashSet::from(["street".to_owned(), "stress".to_owned()]);
        let propose = |text: &str| {
            let tokens: Vec<_> = TOKENS.find_iter(text).collect();
            let lower = tokens
                .iter()
                .map(|w| w.as_str().to_ascii_lowercase())
                .collect();
            Draft {
                text,
                tokens,
                lower,
                arcs: &arcs,
                scores: &[0.8, 0.75],
            }
            .edits(&known)
        };
        let edits = propose("stres");
        assert_eq!(edits.len(), 2);
        assert!(conflicts(&edits[0], &edits[1]));
        assert!(edits.iter().all(|e| e.x.len() == DIM));
        for text in [
            "No stres",
            "One stres",
            "stres 号",
            "Stres",
            "变量 stres",
            "stres.io",
            "不 stres",
        ] {
            assert!(propose(text).is_empty(), "{text}");
        }
        for w in ["api", "kbps", "street"] {
            assert!(!fragment(w, &known));
        }
    }
}
