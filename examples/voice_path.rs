#[path = "voice_path/choice.rs"]
mod choice;
#[path = "voice_path/draft.rs"]
mod draft;
#[path = "voice_path/pairs.rs"]
mod pairs;
#[path = "voice_path/risk.rs"]
mod risk;
use serde::Deserialize;
use std::io::{self, BufRead, Write};
use std::time::Instant;

const POOL: usize = 4096;
const CHANNELS: usize = 512;
const MAX_FRAMES: usize = 384;
const FEATURES: usize = 110;
const WIDTH: usize = 32;
const HEAD: usize = WIDTH / 2;

#[derive(Deserialize, serde::Serialize, Clone)]
struct Arc(String, u32, u32, Vec<f32>);

fn distance(gap: u32) -> usize {
    [3, 8, 19].partition_point(|&n| n < gap)
}

impl Arc {
    fn guide(&self) -> bool {
        self.3[0] < 0. || self.3[20] > 0. || self.3[41] > 0.
    }

    fn relation(&self, other: &Self) -> usize {
        let bucket = if self.1 > other.2 {
            3 + distance(self.1 - other.2)
        } else if other.1 > self.2 {
            7 + distance(other.1 - self.2)
        } else if self.1 == other.1 {
            1
        } else {
            2
        };
        bucket + 11 * usize::from(self.0 == other.0)
    }
}

#[derive(Deserialize)]
struct Linear {
    #[serde(deserialize_with = "columns")]
    weight: Vec<Vec<f32>>,
    bias: Vec<f32>,
}

fn columns<'de, D: serde::Deserializer<'de>>(input: D) -> Result<Vec<Vec<f32>>, D::Error> {
    let rows = Vec::<Vec<f32>>::deserialize(input)?;
    let n = rows.first().map_or(0, Vec::len);
    if !(1..=CHANNELS).contains(&n) || rows.len() > WIDTH * 3 || rows.iter().any(|r| r.len() != n) {
        return Err(serde::de::Error::custom("权重矩阵维度不一致"));
    }
    Ok((0..n)
        .map(|j| rows.iter().map(|row| row[j]).collect())
        .collect())
}

fn dot(x: &[f32], y: &[f32]) -> f32 {
    x.iter().zip(y).map(|(a, b)| a * b).sum()
}

impl Linear {
    fn fits(&self, n: usize, m: usize) -> bool {
        self.bias.len() == m
            && self.weight.len() == n
            && self.weight.iter().all(|w| w.len() == m && finite(w))
            && finite(&self.bias)
    }

    fn apply<const M: usize>(&self, x: &[f32]) -> [f32; M] {
        let mut y = [0.; M];
        for (col, &v) in self.weight.iter().zip(x) {
            for (e, &w) in y.iter_mut().zip(col) {
                *e += v * w;
            }
        }
        std::array::from_fn(|i| y[i] + self.bias[i])
    }
}

#[derive(Deserialize)]
struct Norm {
    weight: [f32; WIDTH],
    bias: [f32; WIDTH],
}

type Row = [f32; WIDTH];

fn finite(xs: &[f32]) -> bool {
    xs.iter().all(|v| v.is_finite())
}

impl Norm {
    fn residual(&self, x: Row, y: Row) -> Row {
        let z: Row = std::array::from_fn(|i| x[i] + y[i]);
        let mean = z.iter().sum::<f32>() / WIDTH as f32;
        let v = z.map(|a| a - mean);
        let scale = (dot(&v, &v) / WIDTH as f32 + 1e-5).sqrt().recip();
        std::array::from_fn(|i| v[i] * scale * self.weight[i] + self.bias[i])
    }
}

#[derive(Deserialize)]
struct Model {
    #[serde(flatten)]
    words: Encoder,
    readout: Linear,
    acoustic: Option<Acoustic>,
}

#[derive(Deserialize)]
struct Acoustic {
    #[serde(flatten)]
    frames: Encoder,
    fusion: Linear,
}

#[derive(Deserialize)]
struct Encoder {
    mean: Vec<f32>,
    std: Vec<f32>,
    input: Linear,
    qkv: Linear,
    time: [[f32; 22]; 2],
    out: Linear,
    norm: Norm,
    up: Linear,
    down: Linear,
    last: Norm,
}

fn sigmoid(x: f32) -> f32 {
    (1. + (-x).exp()).recip()
}

fn silu(x: f32) -> f32 {
    x * sigmoid(x)
}

impl Encoder {
    fn valid(&self, dim: usize) -> bool {
        self.mean.len() == dim
            && finite(&self.mean)
            && self.time.iter().all(|b| finite(b))
            && [&self.norm, &self.last]
                .iter()
                .all(|n| finite(&n.weight) && finite(&n.bias))
            && self.std.len() == dim
            && self.std.iter().all(|&x| x.is_finite() && x > 0.)
            && self.input.fits(dim, WIDTH)
            && self.qkv.fits(WIDTH, WIDTH * 3)
            && self.out.fits(WIDTH, WIDTH)
            && self.up.fits(WIDTH, WIDTH * 2)
            && self.down.fits(WIDTH * 2, WIDTH)
    }

    fn project<const N: usize>(&self, features: &[f32]) -> Row {
        let z: [f32; N] =
            std::array::from_fn(|i| ((features[i] - self.mean[i]) / self.std[i]).clamp(-5., 5.));
        self.input.apply(&z)
    }

    fn encode(
        &self,
        x: &[Row],
        queries: impl Iterator<Item = usize>,
        keys: impl ExactSizeIterator<Item = usize> + Clone,
        relation: impl Fn(usize, usize) -> usize,
    ) -> Vec<Row> {
        let mut logits = vec![0.; keys.len()];
        let qkv: Vec<[f32; WIDTH * 3]> = x.iter().map(|z| self.qkv.apply(z)).collect();
        queries
            .map(|i| {
                let mut context = [0.; WIDTH];
                for (head, bias) in self.time.iter().enumerate() {
                    let start = head * HEAD;
                    let query = &qkv[i][start..start + HEAD];
                    for (score, j) in logits.iter_mut().zip(keys.clone()) {
                        let k = WIDTH + start;
                        let relation = if i == j { 0 } else { relation(i, j) };
                        *score = dot(query, &qkv[j][k..k + HEAD]) * 0.25 + bias[relation];
                    }
                    let max = logits.iter().copied().fold(f32::NEG_INFINITY, f32::max);
                    let mut sum = 0.;
                    for (score, j) in logits.iter().zip(keys.clone()) {
                        let v = &qkv[j];
                        let p = (score - max).exp();
                        sum += p;
                        for k in start..start + HEAD {
                            context[k] += p * v[WIDTH * 2 + k];
                        }
                    }
                    for v in &mut context[start..start + HEAD] {
                        *v /= sum;
                    }
                }
                let h = self.norm.residual(x[i], self.out.apply(&context));
                let ff = self.up.apply::<{ WIDTH * 2 }>(&h).map(silu);
                self.last.residual(h, self.down.apply(&ff))
            })
            .collect()
    }
}

impl Acoustic {
    fn fuse(&self, frames: &[Vec<f32>], arcs: &[Arc], words: &mut [Row]) {
        let x: Vec<_> = frames
            .iter()
            .map(|f| self.frames.project::<CHANNELS>(f).map(silu))
            .collect();
        let hidden = self.frames.encode(&x, 0..x.len(), 0..x.len(), |i, j| {
            (if i > j { 14 } else { 18 }) + distance(i.abs_diff(j) as u32)
        });
        for (word, arc) in words.iter_mut().zip(arcs) {
            let span = &hidden[arc.1 as usize..=arc.2 as usize];
            let pooled: Row =
                std::array::from_fn(|k| span.iter().map(|v| v[k]).sum::<f32>() / span.len() as f32);
            for (w, h) in word.iter_mut().zip(self.fusion.apply::<WIDTH>(&pooled)) {
                *w += h;
            }
        }
    }
}

impl Model {
    fn valid(&self) -> bool {
        self.words.valid(FEATURES)
            && self.readout.fits(WIDTH, 1)
            && self
                .acoustic
                .as_ref()
                .is_none_or(|a| a.frames.valid(CHANNELS) && a.fusion.fits(WIDTH, WIDTH))
    }

    fn scores(&self, arcs: &[Arc], frames: &[Vec<f32>], sparse: bool) -> Vec<f32> {
        let keys = attention_keys(arcs, sparse);
        self.batch(arcs, frames, 0..arcs.len(), keys.into_iter())
    }

    fn batch(
        &self,
        arcs: &[Arc],
        frames: &[Vec<f32>],
        queries: impl Iterator<Item = usize>,
        keys: impl ExactSizeIterator<Item = usize> + Clone,
    ) -> Vec<f32> {
        let mut words: Vec<_> = arcs
            .iter()
            .map(|a| self.words.project::<FEATURES>(&a.3))
            .collect();
        if let Some(a) = &self.acoustic {
            a.fuse(frames, arcs, &mut words);
        }
        for w in &mut words {
            *w = w.map(silu);
        }
        self.words
            .encode(&words, queries, keys, |i, j| arcs[i].relation(&arcs[j]))
            .iter()
            .map(|z| sigmoid(self.readout.apply::<1>(z)[0]))
            .collect()
    }
}

// Every arc is a query. Sparse attention takes its keys from the two original paths.
fn attention_keys(arcs: &[Arc], sparse: bool) -> Vec<usize> {
    let mut keys: Vec<_> = (0..arcs.len())
        .filter(|&i| !sparse || arcs[i].guide())
        .collect();
    if keys.is_empty() && !arcs.is_empty() {
        keys.push(0);
    }
    keys
}

fn shortlist(arcs: &[Arc], scores: &[f32], ratio: f32) -> Vec<usize> {
    let mut peak = std::collections::HashMap::<u32, f32>::new();
    for (a, &p) in arcs.iter().zip(scores) {
        if !anchor(&a.0) {
            let top = peak.entry(a.1).or_default();
            *top = top.max(p);
        }
    }
    let mut english: Vec<_> = (0..arcs.len())
        .filter(|&i| {
            let a = &arcs[i];
            !anchor(&a.0) && (a.guide() || scores[i] >= (peak[&a.1] * ratio).max(0.01))
        })
        .collect();
    if english.len() > 112 {
        english.sort_by(|&a, &b| {
            arcs[b]
                .guide()
                .cmp(&arcs[a].guide())
                .then_with(|| scores[b].total_cmp(&scores[a]))
        });
        english.truncate(112);
        english.sort_unstable();
    }
    let mut selected = english.into_iter().peekable();
    arcs.iter()
        .enumerate()
        .filter_map(|(i, a)| (anchor(&a.0) || selected.next_if_eq(&i).is_some()).then_some(i))
        .collect()
}

fn candidates(gate: &Model, arcs: &[Arc], ratio: f32) -> Result<Vec<usize>, &'static str> {
    let prior = gate.scores(arcs, &[], true);
    if !finite(&prior) {
        return Err("无效初筛分数");
    }
    Ok(shortlist(arcs, &prior, ratio))
}

fn route(
    gate: &Model,
    joint: &Model,
    arcs: &[Arc],
    frames: &[Vec<f32>],
) -> Result<Vec<f32>, &'static str> {
    let keep = candidates(gate, arcs, 0.10)?;
    let reduced: Vec<_> = keep.iter().map(|&i| arcs[i].clone()).collect();
    let mut scores = vec![0.; arcs.len()];
    for (i, p) in keep.into_iter().zip(joint.scores(&reduced, frames, false)) {
        scores[i] = p;
    }
    Ok(scores)
}

fn aligned(id: &str, arcs: &[Arc], frame_id: &str, frames: &[Vec<f32>]) -> bool {
    id == frame_id && valid_frames(arcs, frames)
}

fn valid_frames(arcs: &[Arc], frames: &[Vec<f32>]) -> bool {
    (1..=MAX_FRAMES).contains(&frames.len())
        && arcs.iter().all(|a| (a.2 as usize) < frames.len())
        && frames
            .iter()
            .all(|f| f.len() == CHANNELS && f.iter().all(|v| v.is_finite()))
}

// Both frame bounds belong to the word. A blank path wins ties.
fn path(arcs: &[Arc], scores: &[f32], cost: f32) -> Vec<usize> {
    let mut best = vec![0.; arcs.len() + 1];
    let mut take = vec![None; arcs.len()];
    for (i, arc) in arcs.iter().enumerate() {
        let prev = arcs[..i].partition_point(|a| a.2 < arc.1);
        let value = best[prev] + (scores[i] - cost);
        best[i + 1] = best[i];
        if value > best[i] {
            best[i + 1] = value;
            take[i] = Some(prev);
        }
    }
    let mut end = arcs.len();
    let mut result = Vec::new();
    while end > 0 {
        end -= 1;
        if let Some(prev) = take[end] {
            result.push(end);
            end = prev;
        }
    }
    result.reverse();
    result
}

fn anchor(w: &str) -> bool {
    matches!(w.chars().next(), Some('一'..='鿿' | '0'..='9')) && w.chars().count() == 1
}

fn valid(arcs: &[Arc]) -> bool {
    within(arcs, 112)
}

fn within(arcs: &[Arc], limit: usize) -> bool {
    let mut previous = None;
    let mut count = 0;
    let mut ids = std::collections::HashSet::new();
    arcs.len() <= limit + 80
        && arcs.is_sorted_by_key(|a| a.2)
        && arcs.iter().all(|Arc(w, l, r, x)| {
            if l > r
                || x.len() != FEATURES
                || !x.iter().all(|v| v.is_finite())
                || !ids.insert((w, l, r))
            {
                return false;
            }
            if anchor(w) {
                count += 1;
                l == r && x[0] == -1. && previous.replace(l) != Some(l)
            } else {
                !w.is_empty() && w.bytes().all(|b| b.is_ascii_lowercase()) && x[0] >= 0.
            }
        })
        && count <= 80
        && arcs.len() - count <= limit
}

fn blocked(arcs: &[Arc]) -> Vec<bool> {
    let fixed: Vec<_> = arcs.iter().filter(|a| anchor(&a.0)).map(|a| a.1).collect();
    arcs.iter()
        .map(|a| {
            let start = fixed.partition_point(|&t| t < a.1.saturating_sub(1));
            fixed
                .get(start)
                .is_some_and(|&t| t <= a.2.saturating_add(1))
        })
        .collect()
}

fn protected_path(arcs: &[Arc], scores: &[f32], cost: f32) -> Vec<usize> {
    let weights: Vec<_> = arcs
        .iter()
        .zip(scores)
        .zip(blocked(arcs))
        .map(|((a, &p), blocked)| {
            if anchor(&a.0) {
                1. + cost
            } else if blocked {
                0.
            } else {
                p
            }
        })
        .collect();
    path(arcs, &weights, cost)
}

// Each interval competes with the best complete path through it, including both flanks.
fn lattice(arcs: &[Arc], scores: &[f32], cost: f32, width: usize) -> Vec<usize> {
    let blocked = blocked(arcs);
    let mut prefix = vec![0f32; arcs.len() + 1];
    let mut suffix = prefix.clone();
    let mut edges = Vec::new();
    for (i, arc) in arcs.iter().enumerate() {
        prefix[i + 1] = prefix[i];
        if !blocked[i] {
            let start = arcs[..i].partition_point(|a| a.2 < arc.1);
            let gain = scores[i] - cost;
            prefix[i + 1] = prefix[i + 1].max(prefix[start] + gain);
            edges.push((start, i, gain));
        }
    }
    let mut reverse = edges.iter().rev().peekable();
    for i in (0..arcs.len()).rev() {
        suffix[i] = suffix[i].max(suffix[i + 1]);
        if let Some(&(start, _, gain)) = reverse.next_if(|edge| edge.1 == i) {
            suffix[start] = suffix[start].max(suffix[i + 1] + gain);
        }
    }
    let mut selected = protected_path(arcs, scores, cost);
    let mut keep = vec![false; arcs.len()];
    for &i in &selected {
        keep[i] = true;
    }
    let mut load = vec![0; arcs.len()];
    for &(start, i, _) in &edges {
        if keep[i] {
            load[start..=i].fill(1);
        }
    }
    let rank = |&(start, i, gain): &(usize, usize, f32)| prefix[start] + gain + suffix[i + 1];
    edges.sort_by(|a, b| rank(b).total_cmp(&rank(a)));
    for (start, i, _) in edges {
        if !keep[i] && load[start..=i].iter().all(|&n| n < width) {
            for n in &mut load[start..=i] {
                *n += 1;
            }
            selected.push(i);
        }
    }
    selected.sort_unstable();
    selected
}

fn marginals(arcs: &[Arc], scores: &[f32]) -> Result<Vec<f32>, Box<dyn std::error::Error>> {
    // A blocked interval must earn its own boundary review, never vote for another span.
    let forbidden = blocked(arcs);
    let free: Vec<_> = (0..arcs.len()).filter(|&i| !forbidden[i]).collect();
    let graph: Vec<_> = free
        .iter()
        .map(|&i| {
            let a = &arcs[i];
            let p = f64::from(scores[i]).clamp(1e-9, 1. - 1e-9);
            (a.1, a.2, false, 0., (p / (1. - p)).ln())
        })
        .collect();
    let (_, p) = risk::objective(&graph, 1.)?;
    // Share mass only among mutually exclusive spellings of one occurrence.
    let mut order: Vec<_> = (0..free.len()).collect();
    order.sort_by(|&i, &j| p[j].total_cmp(&p[i]));
    let mut used = vec![false; free.len()];
    let mut support = scores.to_vec();
    for i in order {
        if used[i] {
            continue;
        }
        let Arc(word, l, r, _) = &arcs[free[i]];
        let t = l + (r - l) / 2;
        let group = |j: usize| {
            let a = &arcs[free[j]];
            &a.0 == word && a.1 <= t && t <= a.2
        };
        let total: f64 = (0..p.len())
            .filter(|&j| !used[j] && group(j))
            .map(|j| p[j])
            .sum();
        for (j, taken) in used.iter_mut().enumerate() {
            if !*taken && group(j) {
                *taken = true;
                support[free[j]] = total.min(1.) as f32;
            }
        }
    }
    Ok(support)
}

fn resolve_boundary(arcs: &[Arc], scores: &[f32], cost: f32, picks: &mut [usize]) {
    const GUARDED: &str = "0123456789不未无勿没别禁止否一七万三两九二五亖京亿什仟仨伍佰俩倆億兆兩八六十千卄卅卌叁参參叄四壱壹幺廾廿弌弍弎弐拐拾捌柒洞漆玖百皕秭肆萬貮貳贰鈎钩阡陆陌陸零";
    let mut swap = None;
    for (i, Arc(word, l, r, x)) in arcs.iter().enumerate() {
        // Require the English greedy path, dictionary and majority frame mass to agree.
        if scores[i] <= cost
            || scores[i] < 0.8
            || x[0] <= 0.
            || x[2] != 1.
            || x[41] != 1.
            || x[53] <= 0.5
            || word.len() < 2
            || qingyan::text::protected_english(word, &[])
        {
            continue;
        }
        let mut nearby = picks.iter().copied().enumerate().filter(|&(_, j)| {
            let Arc(w, a, b, _) = &arcs[j];
            let margin = u32::from(anchor(w));
            *a <= r.saturating_add(margin) && *b >= l.saturating_sub(margin)
        });
        let Some((pos, j)) = nearby.next() else {
            continue;
        };
        let Arc(w, t, _, _) = &arcs[j];
        if nearby.next().is_some()
            || !anchor(w)
            || t < l
            || t > r
            || GUARDED.contains(w)
            || scores[i] - scores[j] < 0.3
        {
            continue;
        }
        if swap.replace((pos, i)).is_some() {
            return;
        }
    }
    if let Some((pos, i)) = swap {
        picks[pos] = i;
    }
}

// Longest ordered subsequence with non-overlapping, inclusive frame spans.
fn ceiling(arcs: &[Arc], words: &[String], protect: bool) -> usize {
    let blocked = blocked(arcs);
    let mut prev = vec![0; arcs.len() + 1];
    let mut next = prev.clone();
    for w in words {
        for (i, a) in arcs.iter().enumerate() {
            next[i + 1] = prev[i + 1].max(next[i]);
            if a.0 == *w && !(protect && blocked[i]) {
                let end = arcs[..i].partition_point(|b| b.2 < a.1);
                next[i + 1] = next[i + 1].max(prev[end] + 1);
            }
        }
        std::mem::swap(&mut prev, &mut next);
    }
    prev[arcs.len()]
}

fn coverage(path: &str) -> Result<(), Box<dyn std::error::Error>> {
    let mut refs = io::BufReader::new(std::fs::File::open(path)?).lines();
    let mut out = io::BufWriter::new(io::stdout().lock());
    for line in io::stdin().lock().lines() {
        let (id, arcs): (String, Vec<Arc>) = serde_json::from_str(&line?)?;
        let (key, words): (String, Vec<String>) =
            serde_json::from_str(&refs.next().ok_or("缺少参考词")??)?;
        if !valid(&arcs)
            || id.trim().is_empty()
            || key != id
            || words
                .iter()
                .any(|w| w.is_empty() || !w.bytes().all(|b| b.is_ascii_lowercase()))
        {
            return Err("候选或参考词有误".into());
        }
        serde_json::to_writer(
            &mut out,
            &(
                id,
                words.len(),
                ceiling(&arcs, &words, false),
                ceiling(&arcs, &words, true),
            ),
        )?;
        writeln!(out)?;
    }
    if refs.next().is_some() {
        return Err("存在多余的参考词".into());
    }
    Ok(out.flush()?)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let name = args.next().ok_or(
        "用法  voice_path --stream|--stream-local gate.json joint.json < chunks\n      voice_path --pairs gate.json joint.json graph frames < pool\n      voice_path --matrix drafts links.json < pairs\n      voice_path --choose drafts rank.json < pairs\n      voice_path --align|--nbest|--sentences|--consensus|--local drafts < pairs\n      voice_path --features drafts < pairs\n      voice_path --finish drafts judge.json < pairs\n      voice_path model.json cost [--joint|--dynamic|--posterior|--lattice N|--screen|--early|--route gate.json] [frames.jsonl] < arcs.jsonl",
    )?;
    if matches!(
        name.as_str(),
        "--sentences"
            | "--consensus"
            | "--local"
            | "--matrix"
            | "--choose"
            | "--align"
            | "--nbest"
            | "--finish"
            | "--features"
    ) {
        return draft::run(&name, args);
    }
    if matches!(name.as_str(), "--stream" | "--stream-local") {
        return pairs::stream(name == "--stream-local", args);
    }
    if name == "--pairs" {
        return pairs::run(args);
    }
    if name == "--coverage" {
        let refs = args.next().ok_or("缺少参考词文件")?;
        if args.next().is_some() {
            return Err("用法  voice_path --coverage refs.jsonl < arcs.jsonl".into());
        }
        return coverage(&refs);
    }
    let cost: f32 = args.next().ok_or("缺少选词门槛")?.parse()?;
    let model: Model = serde_json::from_slice(&std::fs::read(name)?)?;
    let mode = args.next();
    let joint = mode.is_some();
    let sparse = matches!(mode.as_deref(), Some("--screen" | "--early"));
    if sparse && model.acoustic.is_some() {
        return Err("首轮选路需使用无隐层输入的词模型".into());
    }
    let gate = if mode.as_deref() == Some("--route") {
        let path = args.next().ok_or("缺少初筛模型")?;
        let g: Model = serde_json::from_slice(&std::fs::read(path)?)?;
        if !g.valid() || g.acoustic.is_some() || model.acoustic.is_none() {
            return Err("请同时提供联合声学模型和独立词模型".into());
        }
        Some(g)
    } else {
        None
    };
    let width = if mode.as_deref() == Some("--lattice") {
        let n: usize = args.next().ok_or("缺少每帧词数上限")?.parse()?;
        if !(1..=16).contains(&n) {
            return Err("每帧可留 1 至 16 个词".into());
        }
        Some(n)
    } else {
        None
    };
    let dynamic = match mode.as_deref() {
        None | Some("--joint" | "--lattice") => false,
        Some("--dynamic" | "--posterior" | "--screen" | "--early" | "--route") => true,
        _ => return Err("未知的选路模式".into()),
    };
    let mut input = match (model.acoustic.is_some(), args.next()) {
        (true, Some(path)) if joint => Some(io::BufReader::new(std::fs::File::open(path)?).lines()),
        (false, None) => None,
        _ => return Err("声学模型需要同时提供联合模式和逐帧特征".into()),
    };
    if !model.valid() || !(0.0..=1.0).contains(&cost) || args.next().is_some() {
        return Err("模型或门槛有误".into());
    }
    let mut output = io::BufWriter::new(io::stdout().lock());
    for line in io::stdin().lock().lines() {
        let line = line?;
        let (id, arcs): (String, Vec<Arc>) = if joint {
            serde_json::from_str(&line)?
        } else {
            (String::new(), serde_json::from_str(&line)?)
        };
        if !within(&arcs, if sparse || gate.is_some() { POOL } else { 112 })
            || joint && id.trim().is_empty()
        {
            return Err("候选的区间、顺序或特征有误".into());
        }
        let mut frames = Vec::new();
        if let Some(lines) = &mut input {
            let raw = lines.next().ok_or("缺少逐帧特征")??;
            let (key, data): (String, Vec<Vec<f32>>) = serde_json::from_str(&raw)?;
            if !aligned(&id, &arcs, &key, &data) {
                return Err("声学特征与候选不匹配".into());
            }
            frames = data;
        }
        let start = Instant::now();
        let scores = if let Some(g) = &gate {
            route(g, &model, &arcs, &frames)?
        } else {
            model.scores(&arcs, &frames, sparse)
        };
        if !scores.iter().all(|x| x.is_finite()) {
            return Err("无效分数".into());
        }
        let scores = if mode.as_deref() == Some("--posterior") {
            marginals(&arcs, &scores)?
        } else {
            scores
        };
        if mode.as_deref() == Some("--screen") {
            let kept: Vec<_> = shortlist(&arcs, &scores, cost)
                .into_iter()
                .map(|i| &arcs[i])
                .collect();
            serde_json::to_writer(&mut output, &(id, kept))?;
        } else if let Some(n) = width {
            let kept: Vec<_> = lattice(&arcs, &scores, cost, n)
                .into_iter()
                .map(|i| &arcs[i])
                .collect();
            serde_json::to_writer(&mut output, &(id, kept))?;
        } else if joint {
            let mut picks = protected_path(&arcs, &scores, cost);
            if dynamic {
                resolve_boundary(&arcs, &scores, cost, &mut picks);
            }
            let trace: Vec<_> = picks
                .iter()
                .map(|&i| {
                    let Arc(w, l, r, _) = &arcs[i];
                    (w, l, r, scores[i])
                })
                .collect();
            serde_json::to_writer(
                &mut output,
                &(id, trace, start.elapsed().as_micros(), scores),
            )?;
        } else {
            let picks = path(&arcs, &scores, cost);
            serde_json::to_writer(&mut output, &(picks, scores, start.elapsed().as_micros()))?;
        }
        writeln!(output)?;
        if joint {
            output.flush()?;
        }
    }
    if input.is_some_and(|mut lines| lines.next().is_some()) {
        return Err("存在多余的逐帧特征".into());
    }
    Ok(output.flush()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    pub(super) fn arc(w: &str, a: u32, b: u32) -> Arc {
        Arc(w.into(), a, b, vec![0.; FEATURES])
    }

    #[test]
    fn columns_keep_the_original_order_of_each_dot_product() {
        let m: Linear =
            serde_json::from_str(r#"{"weight":[[1,2,3],[-1,-2,-3]],"bias":[1,-2]}"#).unwrap();
        assert!(m.fits(3, 2));
        assert!(!m.fits(2, 3));
        assert_eq!(m.apply(&[2., 4., 5.]), [26., -27.]);
        assert!(serde_json::from_str::<Linear>(r#"{"weight":[[1],[2,3]],"bias":[0,0]}"#).is_err());
    }

    #[test]
    fn sparse_queries_keep_local_competitors_and_both_tracks() {
        let mut arcs = [
            arc("不", 0, 0),
            arc("now", 0, 0),
            arc("no", 0, 0),
            arc("on", 2, 2),
            arc("at", 2, 2),
            arc("ok", 3, 3),
            arc("it", 4, 4),
        ];
        arcs[0].3[0] = -1.;
        arcs[5].3[20] = 1.;
        arcs[6].3[41] = 1.;
        assert_eq!(attention_keys(&arcs, true), [0, 5, 6]);
        assert_eq!(attention_keys(&arcs[1..5], true), [0]);
        assert_eq!(attention_keys(&arcs, false).len(), arcs.len());
        assert!(attention_keys(&[], true).is_empty());
        let p = [0.99, 0.8, 0.07, 0.02, 0.009, 0., 0.];
        assert_eq!(shortlist(&arcs, &p, 0.1), [0, 1, 3, 5, 6]);
        assert_eq!(protected_path(&arcs, &p, 0.1), [0]);
    }

    #[test]
    fn a_late_acoustic_peak_can_survive_the_old_word_limit() {
        let mut arcs: Vec<_> = (0..120).map(|i| arc("go", i, i)).collect();
        arcs[0].3[20] = 1.;
        let mut p = vec![0.2; arcs.len()];
        p[0] = 0.;
        p[119] = 0.99;
        assert!(!valid(&arcs));
        assert!(within(&arcs, POOL));
        let indices = shortlist(&arcs, &p, 0.1);
        assert_eq!(indices.len(), 112);
        assert_eq!(indices.first(), Some(&0));
        assert_eq!(indices.last(), Some(&119));
        let retained: Vec<_> = indices.iter().map(|&i| arcs[i].clone()).collect();
        assert!(valid(&retained));
        arcs[5].3[20] = f32::NAN;
        assert!(!within(&arcs, POOL));
    }

    #[test]
    fn blocked_word_cannot_lend_its_score_across_a_negation() {
        let arcs = [arc("不", 0, 0), arc("foo", 0, 6), arc("foo", 3, 6)];
        let p = marginals(&arcs, &[0.5, 0.99, 0.01]).unwrap();
        assert_eq!(protected_path(&arcs, &p, 0.5), [0]);
        assert_eq!(p, [0.5, 0.99, 0.01]);
    }

    #[test]
    fn one_wide_arc_cannot_support_two_repetitions() {
        let arcs = [arc("x", 0, 0), arc("x", 0, 2), arc("x", 2, 2)];
        let p = marginals(&arcs, &[0.1, 0.9, 0.1]).unwrap();
        assert_eq!(path(&arcs, &p, 0.2), [1]);
        let p = marginals(&arcs, &[0.8, 0.1, 0.8]).unwrap();
        assert_eq!(path(&arcs, &p, 0.2), [0, 2]);
    }

    #[test]
    fn exclusive_timings_share_word_mass_without_duplicate_votes() {
        let arcs = [arc("x", 0, 2), arc("x", 1, 2), arc("y", 1, 3)];
        let p = marginals(&arcs, &[0.5; 3]).unwrap();
        assert_eq!(p, [0.5, 0.5, 0.25]);
    }

    #[test]
    fn ceiling_respects_order_repeated_words_and_protected_frames() {
        let arcs = [
            arc("a", 0, 1),
            arc("b", 1, 1),
            arc("字", 2, 2),
            arc("a", 4, 5),
        ];
        let words = |w: &[&str]| w.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(ceiling(&arcs, &words(&["a", "b"]), false), 1);
        assert_eq!(ceiling(&arcs, &words(&["b", "a"]), false), 2);
        assert_eq!(ceiling(&arcs, &words(&["a", "a", "a"]), false), 2);
        assert_eq!(ceiling(&arcs, &words(&["a", "b", "a"]), true), 1);
        assert_eq!(ceiling(&[], &words(&["a"]), true), 0);
    }

    #[test]
    fn lattice_prefers_compatible_alternatives_and_protects_anchors() {
        let arcs = [
            arc("left", 0, 0),
            arc("next", 0, 0),
            arc("wide", 0, 1),
            arc("right", 1, 1),
            arc("unsafe", 2, 2),
            arc("三", 3, 3),
        ];
        let scores = [0.9, 0.6, 0.95, 0.9, 1., 0.];
        assert_eq!(lattice(&arcs, &scores, 0.2, 1), [0, 3, 5]);
        assert_eq!(lattice(&arcs, &scores, 0.2, 2), [0, 1, 3, 5]);
        assert_eq!(lattice(&arcs, &scores, 0.2, 3), [0, 1, 2, 3, 5]);
        assert!(lattice(&[], &[], 0.2, 2).is_empty());
    }

    #[test]
    fn reject_overflowing_weights() {
        let layer: Linear = serde_json::from_str(r#"{"weight":[[1.0]],"bias":[1e100]}"#).unwrap();
        assert!(!layer.fits(1, 1));
    }

    #[test]
    fn require_matching_frames_and_inclusive_end() {
        let arcs = [arc("ok", 0, 1)];
        let mut data = vec![vec![0.; CHANNELS]; 2];
        assert!(aligned("a", &arcs, "a", &data));
        assert!(!aligned("a", &arcs, "b", &data));
        assert!(!aligned("a", &arcs, "a", &data[..1]));
        data[1][0] = f32::NAN;
        assert!(!aligned("a", &arcs, "a", &data));
        data[1].clear();
        assert!(!aligned("a", &arcs, "a", &data));
        assert!(!aligned("a", &[], "a", &[]));
    }

    #[test]
    fn prefer_two_disjoint_words_to_one_long_word() {
        let a = [arc("a", 0, 1), arc("ab", 0, 3), arc("b", 2, 3)];
        assert_eq!(path(&a, &[0.7, 0.9, 0.7], 0.2), [0, 2]);
        assert_eq!(path(&a, &[0.7, 0.9, 0.7], 0.6), [1]);
        assert!(path(&a, &[0.7, 0.9, 0.7], 0.9).is_empty());
    }
    #[test]
    fn shared_frame_is_a_conflict_but_repetitions_are_legal() {
        let a = [arc("go", 0, 2), arc("goal", 2, 3), arc("go", 3, 3)];
        assert_eq!(path(&a, &[0.7, 0.8, 0.65], 0.2), [0, 2]);
        assert_eq!(a[0].relation(&a[1]), 2);
        assert_eq!(a[0].relation(&a[2]), 18);
        assert_eq!(a[2].relation(&a[0]), 14);
    }
    #[test]
    fn joint_paths_can_switch_languages_without_displacing_han_or_digits() {
        let mut a = [
            arc("发", 0, 0),
            arc("file", 2, 4),
            arc("five", 3, 5),
            arc("7", 6, 6),
            arc("pm", 8, 9),
        ];
        for i in [0, 3] {
            a[i].3[0] = -1.;
        }
        assert!(valid(&a));
        let scores = [0.01, 0.65, 0.99, 0.02, 0.9];
        assert_eq!(path(&a, &scores, 0.2), [2, 4]);
        assert_eq!(protected_path(&a, &scores, 0.2), [0, 1, 3, 4]);
        assert_eq!(protected_path(&a, &scores, 1.), [0, 3]);
        a[0].3[0] = 0.;
        assert!(!valid(&a));
        a[0].3[0] = -1.;
        a[3].0 = "七点".into();
        assert!(!valid(&a));
    }

    fn candidate(word: &str, t: u32) -> Arc {
        let mut a = arc(word, t, t);
        for j in [0, 2, 41, 53] {
            a.3[j] = 1.;
        }
        a
    }

    fn dynamic(arcs: &[Arc], scores: &[f32]) -> Vec<usize> {
        let mut picks = protected_path(arcs, scores, 0.2);
        resolve_boundary(arcs, scores, 0.2, &mut picks);
        picks
    }

    #[test]
    fn require_one_clear_switch_and_protect_meaning() {
        let mut a = [arc("购", 0, 0), candidate("go", 0)];
        assert_eq!(dynamic(&a, &[0.1, 0.95]), [1]);
        assert_eq!(dynamic(&a, &[0.7, 0.95]), [0]);
        assert_eq!(dynamic(&a, &[0.1, 0.79]), [0]);
        for j in [2, 41, 53] {
            a[1].3[j] = 0.5;
            assert_eq!(dynamic(&a, &[0.1, 0.95]), [0]);
            a[1].3[j] = 1.;
        }
        for word in ["不", "三", "7"] {
            a[0] = arc(word, 0, 0);
            assert_eq!(dynamic(&a, &[0.1, 0.95]), [0]);
        }
        for word in ["one", "million", "never", "tomorrow"] {
            a = [arc("购", 0, 0), candidate(word, 0)];
            assert_eq!(dynamic(&a, &[0.1, 0.95]), [0]);
        }
    }

    #[test]
    fn competing_boundaries_and_adjacent_han_keep_the_fixed_path() {
        let mut a = [arc("购", 0, 0), candidate("go", 0), arc("买", 1, 1)];
        assert_eq!(dynamic(&a, &[0.1, 0.95, 0.1]), [0, 2]);
        a[2] = candidate("goal", 0);
        assert_eq!(dynamic(&a, &[0.1, 0.95, 0.94]), [0]);
        a[1] = candidate("go", 1);
        a[2] = arc("买", 2, 2);
        assert_eq!(dynamic(&a, &[0.1, 0.95, 0.1]), [0, 2]);
    }

    #[test]
    fn reject_invalid_ranges_and_model_input() {
        assert!(valid(&[]));
        assert!(!valid(&[arc("a", 2, 1)]));
        assert!(!valid(&[arc("a", 2, 3), arc("a", 2, 3)]));
        assert!(!valid(&[arc("a", 2, 3), arc("b", 0, 1)]));
        assert!(!valid(&[Arc("abc".into(), 0, 1, vec![])]));
    }
}
