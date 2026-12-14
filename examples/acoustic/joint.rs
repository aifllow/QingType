use super::{BEAM, Frame, TEMPERATURE, greedy, input, masses};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs::File,
    io::{self, BufRead, BufReader, Write},
    path::Path,
    sync::LazyLock,
    time::Instant,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
type Span = (String, u32, u32);
type Arc = (String, u32, u32, Vec<f32>);

#[path = "agree.rs"]
mod agreement;
pub(super) use agreement::run as agree;

fn words(s: &str) -> impl Iterator<Item = &str> {
    s.split(|c: char| !c.is_ascii_alphabetic())
        .filter(|w| !w.is_empty())
}

#[derive(Default)]
struct Counts {
    dictionary: HashSet<String>,
    lower: HashSet<String>,
    terms: HashSet<String>,
    freq: HashMap<String, u32>,
    pairs: HashMap<String, HashMap<String, u32>>,
    before: HashMap<String, u32>,
    after: HashMap<String, u32>,
}

impl Counts {
    fn load(train: &Path, dynamic: bool) -> Result<Self> {
        let mut counts = Self::default();
        for word in BufReader::new(File::open("/usr/share/dict/american-english")?).lines() {
            let word = word?;
            counts.dictionary.insert(word.to_lowercase());
            if !word.bytes().any(|b| b.is_ascii_uppercase()) {
                counts.lower.insert(word);
            }
        }
        #[derive(serde::Deserialize)]
        struct Pack {
            dictionary: HashMap<String, Vec<(String, u32)>>,
        }
        let pack: Pack = serde_json::from_str(include_str!("../../lexicon/v2/2.json"))?;
        counts.terms = pack
            .dictionary
            .into_values()
            .flatten()
            .map(|(name, _)| name.to_ascii_lowercase())
            .collect();
        if train == Path::new("-") {
            return Ok(counts);
        }
        for line in BufReader::new(File::open(train)?).lines() {
            let line = line?;
            let text = line.splitn(4, '\t').nth(3).ok_or("训练清单缺少正文")?;
            if dynamic {
                counts.mixed(text);
            } else {
                counts.observe(text);
            }
        }
        Ok(counts)
    }

    fn observe(&mut self, text: &str) {
        let text = text.to_ascii_lowercase();
        for run in text.split(|c: char| !(c.is_ascii_lowercase() || c == ' ')) {
            self.sequence(words(run));
        }
    }

    fn mixed(&mut self, text: &str) {
        static UNITS: LazyLock<regex::Regex> =
            LazyLock::new(|| regex::Regex::new("[一-鿿0-9]|[a-z]+").unwrap());
        let lower = text.to_lowercase();
        let words = UNITS.find_iter(&lower).map(|m| m.as_str());
        self.sequence(std::iter::once("<").chain(words).chain([">"]));
    }

    fn sequence<'a>(&mut self, words: impl Iterator<Item = &'a str>) {
        let mut prev: Option<&str> = None;
        for word in words {
            *self.freq.entry(word.into()).or_default() += 1;
            if let Some(left) = prev {
                *self
                    .pairs
                    .entry(left.into())
                    .or_default()
                    .entry(word.into())
                    .or_default() += 1;
                if english(left) {
                    *self.before.entry(word.into()).or_default() += 1;
                }
                if english(word) {
                    *self.after.entry(left.into()).or_default() += 1;
                }
            }
            prev = Some(word);
        }
    }

    fn count(&self, a: &str, b: &str) -> f32 {
        self.pairs
            .get(a)
            .and_then(|m| m.get(b))
            .copied()
            .unwrap_or(0) as f32
    }

    fn pair(&self, a: &str, b: &str) -> f32 {
        self.count(a, b).ln_1p()
    }

    fn transition(&self, neighbor: &str, count: f32, switches: &HashMap<String, u32>) -> [f32; 3] {
        if self.freq.is_empty() {
            return [0.; 3];
        }
        let n = self.freq.get(neighbor).copied().unwrap_or(0) as f32;
        let changes = switches.get(neighbor).copied().unwrap_or(0) as f32;
        [
            count.ln_1p(),
            (20. * count / (n + 2.)).ln_1p(),
            (changes + 0.5) / (n + 1.),
        ]
    }

    fn enrich(&self, arcs: &mut [Arc]) {
        let guide = |a: &Arc| a.3[0] < 0. || a.3[20] > 0.;
        for i in 0..arcs.len() {
            let (word, l, r, _) = &arcs[i];
            let left = arcs
                .iter()
                .rfind(|a| guide(a) && a.2 < *l)
                .map_or("<", |a| a.0.as_str());
            let right = arcs
                .iter()
                .find(|a| guide(a) && a.1 > *r)
                .map_or(">", |a| a.0.as_str());
            let before = self.transition(left, self.count(left, word), &self.after);
            let after = self.transition(right, self.count(word, right), &self.before);
            let mut local = [0f32; 2];
            let mut overlap = [0f32; 5];
            let latin = english(word);
            if latin {
                for (_, t, _, x) in arcs.iter().filter(|a| a.3[0] < 0.) {
                    if l <= t && t <= r {
                        local[0] = local[0].max(x[2]);
                    } else if l.abs_diff(*t) == 1 || r.abs_diff(*t) == 1 {
                        local[1] = local[1].max(x[2]);
                    }
                }
            } else {
                local = [flag(english(left)), flag(english(right))];
                for (_, _, _, x) in arcs
                    .iter()
                    .filter(|a| a.3[0] > 0. && a.1 <= *l && *l <= a.2)
                {
                    for (v, j) in overlap.iter_mut().zip([11, 20, 41, 32, 53]) {
                        *v = v.max(x[j]);
                    }
                }
            }
            let freq = self.freq.get(word).copied().unwrap_or(0) as f32;
            let x = &mut arcs[i].3;
            if !latin {
                x[13] = freq.ln_1p();
                x[14..19].copy_from_slice(&overlap);
            }
            x[47..49].copy_from_slice(&local);
            [x[26], x[30], x[51]] = before;
            [x[27], x[31], x[52]] = after;
        }
    }
}

fn english(word: &str) -> bool {
    word.bytes().all(|b| b.is_ascii_lowercase())
}

struct Peak {
    mass: Vec<(u32, f64)>,
    english: f64,
    han: f64,
}

impl Peak {
    fn new(frame: &Frame, labels: &[String]) -> Self {
        let mut mass: Vec<_> = frame
            .iter()
            .map(|&(t, x)| (t, (x / TEMPERATURE).exp()))
            .collect();
        let sum: f64 = mass.iter().map(|x| x.1).sum();
        let (mut english, mut han) = (0., 0.);
        for (t, p) in &mut mass {
            *p /= sum;
            let label = labels[*t as usize].trim_start_matches(' ');
            if !label.is_empty() && label.bytes().all(|c| c.is_ascii_alphabetic()) {
                english += *p;
            }
            if label.chars().any(|c| ('一'..='鿿').contains(&c)) {
                han += *p;
            }
        }
        Self { mass, english, han }
    }
    fn prob(&self, t: u32) -> f32 {
        self.mass
            .iter()
            .find(|x| x.0 == t)
            .map_or(0., |x| x.1 as f32)
    }
}

struct Track {
    raw: Vec<Span>,
    scores: BTreeMap<Span, f64>,
    peaks: Vec<Peak>,
}

fn flag(yes: bool) -> f32 {
    f32::from(yes)
}

impl Track {
    fn new(labels: &[String], frames: &[Frame]) -> Self {
        let scores = masses(labels, frames, BEAM)
            .into_iter()
            .map(|(w, l, r, p)| ((w, l, r), p))
            .collect();
        Self {
            raw: greedy(labels, frames),
            scores,
            peaks: frames.iter().map(|f| Peak::new(f, labels)).collect(),
        }
    }

    fn local(&self, t: u32, i: usize) -> [f32; 5] {
        let f = &self.peaks[i];
        let nearby = &self.peaks[i.saturating_sub(1)..(i + 2).min(self.peaks.len())];
        [
            f.prob(t),
            f.prob(0),
            f.english as f32,
            f.han as f32,
            nearby.iter().map(|p| p.prob(t)).fold(0., f32::max),
        ]
    }

    fn context(&self, c: &Counts, span: &Span, p: f32, original: bool) -> [f32; 21] {
        let (w, a, b) = span;
        let close = || self.raw.iter().filter(|(_, l, r)| l <= b && r >= a);
        let near = || self.raw.iter().filter(|(_, l, _)| a.abs_diff(*l) <= 4);
        let left = self
            .raw
            .iter()
            .rev()
            .find(|(_, _, r)| r < a && a - r < 9)
            .map_or("", |s| s.0.as_str());
        let right = self
            .raw
            .iter()
            .find(|(_, l, _)| l > b && l - b < 9)
            .map_or("", |s| s.0.as_str());
        [
            flag(self.raw.contains(span)),
            flag(close().any(|s| s.0 == *w)),
            flag(near().any(|s| s.0 == *w)),
            flag(close().next().is_none()),
            flag(close().nth(1).is_some()),
            near().count() as f32,
            flag(left == w),
            flag(right == w),
            flag(left.is_empty()),
            flag(right.is_empty()),
            c.pair(left, w),
            c.pair(w, right),
            p,
            flag(p == 0.),
            flag(p > 0.01),
            flag(p > 0.1),
            flag(p > 0.5),
            (1000. * p).ln_1p(),
            p * flag(c.lower.contains(w)),
            p * flag(original),
            p * flag(w.len() == 1),
        ]
    }

    fn windows(&self, l: u32, r: u32, x: &mut Vec<f32>) {
        let (l, r) = (l as usize, r as usize + 1);
        for (start, end) in [
            (l, l + 1),
            (l, r),
            (l.saturating_sub(7), l),
            (r, r + 7),
            (l.saturating_sub(18), l + 19),
        ] {
            let window = &self.peaks[start..end.min(self.peaks.len())];
            let mut v = [0f64; 4];
            for f in window {
                v[0] = v[0].max(f.english);
                v[1] = v[1].max(f.han);
                v[2] += f.english;
                v[3] += f.han;
            }
            x.extend(v.map(|p| p as f32));
        }
    }
}

fn graph(
    labels: &[String],
    tracks: &[Track; 2],
    text: &[String; 5],
    counts: &Counts,
    defer: bool,
) -> Result<Vec<Arc>> {
    let evidence = text
        .each_ref()
        .map(|t| words(t).map(str::to_ascii_lowercase).collect::<Vec<_>>());
    let mut pool: BTreeMap<_, [f64; 2]> = BTreeMap::new();
    for (j, track) in tracks.iter().enumerate() {
        for key in &track.raw {
            pool.entry(key).or_default();
        }
        for (key, &p) in &track.scores {
            pool.entry(key).or_default()[j] = p;
        }
    }
    let mut spans: Vec<_> = pool
        .into_iter()
        .filter(|(k, p)| p[0].max(p[1]) >= 0.001 || tracks.iter().any(|t| t.raw.contains(k)))
        .collect();
    spans.sort_by_key(|((w, a, b), _)| (*b, *a, w.as_str()));
    let mut group = HashMap::<_, Vec<usize>>::new();
    for (i, (k, _)) in spans.iter().enumerate() {
        group.entry(&k.0).or_default().push(i);
    }
    let mut keep = vec![];
    for ids in group.values_mut() {
        let hits = |i: usize| tracks.iter().filter(|t| t.raw.contains(spans[i].0)).count();
        ids.sort_by(|&i, &j| {
            let strength = |k: usize| spans[k].1.iter().sum::<f64>();
            strength(j)
                .total_cmp(&strength(i))
                .then_with(|| hits(j).cmp(&hits(i)))
        });
        let mut starts = Vec::<u32>::new();
        for &i in ids.iter() {
            let ((w, a, b), [p, q]) = spans[i];
            if starts.iter().any(|t| a.abs_diff(*t) <= 2) {
                continue;
            }
            starts.push(*a);
            let common = counts.dictionary.contains(w);
            let original = evidence[4].contains(w);
            let support = evidence[..4].iter().filter(|line| line.contains(w)).count();
            let close = tracks
                .iter()
                .filter(|t| t.raw.iter().any(|(v, l, r)| v == w && l <= b && r >= a))
                .count();
            let priority = 3. * hits(i) as f64
                + 1.5 * close as f64
                + 0.5 * (flag(common) + flag(original)) as f64
                + 0.13 * support as f64
                + (p.max(q) + 0.001).ln();
            keep.push((priority, i, support, original));
        }
    }
    if defer {
        if keep.len() > 4096 {
            return Err("候选超过 4096 个，请分段解码".into());
        }
    } else {
        keep.sort_by(|a, b| b.0.total_cmp(&a.0).then(b.1.cmp(&a.1)));
        keep.truncate(112);
    }
    keep.sort_unstable_by_key(|k| k.1);
    let mut arcs = Vec::with_capacity(keep.len() + 80);
    for (_, i, support, original) in keep {
        let (key @ (w, a, b), mass) = spans[i];
        let [p, q] = mass;
        let (lo, hi) = (p.min(q), p.max(q));
        let n = evidence[4].len();
        let mut x = Vec::with_capacity(110);
        x.extend([
            1.,
            flag(counts.dictionary.contains(w)),
            flag(counts.lower.contains(w)),
            flag(counts.terms.contains(w)),
            flag(w.len() == 1),
            flag(w.len() == 2),
            flag(w.len() >= 3),
            w.len() as f32 / 10.,
            (b - a) as f32 / 6.,
            (counts.freq.get(w).copied().unwrap_or(0) as f32).ln_1p(),
            flag(original),
            support as f32,
            flag(support >= 2),
            flag(n == 0),
            n.min(5) as f32 / 5.,
            lo as f32,
            hi as f32,
            (p * q) as f32,
            (p - q).abs() as f32,
            (1000. * lo).ln_1p() as f32,
        ]);
        for (t, p) in tracks.iter().zip(mass) {
            x.extend(t.context(counts, key, p as f32, original));
        }
        for (j, t) in tracks.iter().enumerate() {
            let total: f64 = group[w]
                .iter()
                .filter(|&&k| spans[k].0.1.abs_diff(*a) <= 2)
                .map(|&k| spans[k].1[j])
                .sum();
            x.extend([total.min(1.) as f32, (1000. * total).ln_1p() as f32]);
            t.windows(*a, *b, &mut x);
        }
        let function = matches!(
            w.as_str(),
            "a" | "an"
                | "the"
                | "is"
                | "to"
                | "of"
                | "and"
                | "for"
                | "you"
                | "it"
                | "in"
                | "on"
                | "so"
                | "my"
                | "was"
                | "at"
                | "that"
                | "we"
                | "with"
                | "but"
        );
        x.extend([
            flag(w.ends_with('s')),
            flag(w == "i"),
            flag(function),
            (group[w].len() as f32).sqrt(),
        ]);
        arcs.push((w.clone(), *a, *b, x));
    }
    let limit = arcs.len() + 80;
    let mut last = 0;
    for (i, f) in tracks[0].peaks.iter().enumerate() {
        let t = f.mass[0].0;
        if std::mem::replace(&mut last, t) == t || t == 0 {
            continue;
        }
        let label = labels[t as usize].trim_start_matches(' ');
        if !matches!(label.chars().next(), Some('一'..='鿿' | '0'..='9'))
            || label.chars().count() != 1
        {
            continue;
        }
        let mut x = vec![0.; 110];
        x[0] = -1.;
        x[1] = flag(label.is_ascii());
        for (chunk, track) in x[2..12].as_chunks_mut::<5>().0.iter_mut().zip(tracks) {
            chunk.copy_from_slice(&track.local(t, i));
        }
        if arcs.len() == limit {
            return Err("保护字超过 80 个，请分段解码".into());
        }
        arcs.push((label.to_owned(), i as u32, i as u32, x));
    }
    arcs.sort_by_key(|arc| arc.2);
    Ok(arcs)
}

pub(super) fn build(
    labels: &[String],
    english: &Path,
    drafts: &Path,
    train: &Path,
    dynamic: bool,
    defer: bool,
) -> Result<()> {
    let counts = Counts::load(train, dynamic)?;
    let mut other = BufReader::new(File::open(english)?).lines();
    let mut text = BufReader::new(File::open(drafts)?).lines();
    let mut out = io::LineWriter::new(io::stdout().lock());
    let mut times = vec![];
    for line in io::stdin().lock().lines() {
        let (id, main) = input(&line?, labels.len())?;
        let (alt, second) = input(&other.next().ok_or("缺少英文帧")??, labels.len())?;
        let (key, draft): (String, [String; 5]) =
            serde_json::from_str(&text.next().ok_or("缺少识别稿")??)?;
        if id != alt || id != key || main.len() != second.len() {
            return Err(format!("录音或帧数不匹配 {id}").into());
        }
        let clock = Instant::now();
        let tracks = [main, second].map(|f| Track::new(labels, &f));
        let mut arcs = graph(labels, &tracks, &draft, &counts, defer)?;
        if dynamic {
            counts.enrich(&mut arcs);
        }
        times.push(clock.elapsed().as_micros());
        serde_json::to_writer(&mut out, &(id, arcs))?;
        writeln!(out)?;
    }
    if other.next().is_some() || text.next().is_some() {
        return Err("三路数据行数不一致".into());
    }
    super::timing(times);
    Ok(out.flush()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode(main: &[u32], english: &[u32]) -> Result<Vec<Arc>> {
        let labels = ["", "中", "7", " Go"].map(String::from);
        let tracks = [main, english].map(|ids| {
            let frames = ids.iter().map(|&i| vec![(i, 0.)]).collect::<Vec<_>>();
            Track::new(&labels, &frames)
        });
        graph(
            &labels,
            &tracks,
            &Default::default(),
            &Counts::default(),
            false,
        )
    }

    #[test]
    fn blanks_separate_repeats_and_both_languages_share_frames() {
        let arcs = decode(&[1, 1, 0, 1, 2], &[0, 0, 0, 3, 0]).unwrap();
        assert!(arcs.iter().all(|a| a.3.len() == 110));
        let peaks: Vec<_> = arcs
            .iter()
            .filter(|a| a.3[0] < 0.)
            .map(|a| (a.0.as_str(), a.1))
            .collect();
        assert_eq!(peaks, [("中", 0), ("中", 3), ("7", 4)]);
        assert!(arcs.iter().any(|a| a.0 == "go" && a.1 == 3 && a.2 == 3));
    }

    #[test]
    fn never_discard_protected_frames_on_overflow() {
        let ids: Vec<_> = [1, 2].into_iter().cycle().take(81).collect();
        assert!(decode(&ids, &ids).is_err());
    }

    #[test]
    fn word_pairs_stop_at_language_or_punctuation_boundaries() {
        let mut c = Counts::default();
        c.observe("a shared 中文 meeting, Friday morning");
        assert!(c.pair("friday", "morning") > 0.);
        assert_eq!(c.pair("shared", "meeting"), 0.);
        assert_eq!(c.pair("meeting", "friday"), 0.);
    }

    #[test]
    fn mixed_context_compares_overlapping_languages() {
        let mut c = Counts::default();
        c.mixed("中，GO 7");
        let mut arcs = decode(&[1, 1, 0, 2], &[3, 0, 0, 0]).unwrap();
        c.enrich(&mut arcs);
        let x = |w: &str| &arcs.iter().find(|a| a.0 == w).unwrap().3;
        assert_eq!(x("中")[13], 1f32.ln_1p());
        assert_eq!(x("中")[16], 1.);
        assert_eq!(x("中")[52], 0.75);
        assert_eq!(x("go")[47], 1.);
        assert_eq!(x("go")[48], 0.);
        assert_eq!(x("go")[27], 1f32.ln_1p());
        assert_eq!(x("go")[51], 0.25);
        assert_eq!(x("go")[52], 0.75);
    }
}
