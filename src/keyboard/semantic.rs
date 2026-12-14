use super::{Choice, protected, tail};
use rmpv::{Value, ValueRef, decode::read_value_ref};
use std::{
    cell::RefCell, collections::HashMap, fs, io::Read, os::unix::fs::FileExt, path::Path, rc::Rc,
};

const D: usize = 256;
const HEAD: usize = 64;
const VOCAB: usize = 21128;

fn tensor(node: &Value, size: usize) -> Option<Vec<f32>> {
    let (1, mut bytes) = node.as_ext()? else {
        return None;
    };
    let v = read_value_ref(&mut bytes).ok()?;
    let ValueRef::Binary(values) = v.index(2) else {
        return None;
    };
    if v.index(1).to_owned().as_str() != Some("float32") || values.len() != size * 4 {
        return None;
    }
    Some(
        values
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b))
            .collect(),
    )
}

pub(super) fn gelu(values: &mut [f32]) {
    for x in values {
        *x *= 0.5 * (1. + (0.7978846 * *x * (1. + 0.044715 * *x * *x)).tanh());
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
pub(super) fn gelu8(a: std::arch::x86_64::__m256) -> std::arch::x86_64::__m256 {
    use std::arch::x86_64::*;
    let scale = _mm256_set1_ps;
    // (1+tanh(t))/2 = 1/(1+exp(-2t)). Evaluate exp(z) as
    // 2^n times a sixth-degree Taylor polynomial on [-ln(2)/2, ln(2)/2].
    let z = _mm256_mul_ps(
        _mm256_mul_ps(scale(-1.5957692), a),
        _mm256_add_ps(
            scale(1.),
            _mm256_mul_ps(_mm256_mul_ps(scale(0.044715), a), a),
        ),
    );
    let z = _mm256_min_ps(_mm256_max_ps(z, scale(-32.)), scale(32.));
    let n = _mm256_cvtps_epi32(_mm256_mul_ps(z, scale(std::f32::consts::LOG2_E)));
    let nf = _mm256_cvtepi32_ps(n);
    let r = _mm256_sub_ps(
        _mm256_sub_ps(z, _mm256_mul_ps(nf, scale(0.693_359_4))),
        _mm256_mul_ps(nf, scale(-0.00021219444)),
    );
    let mut p = scale(1. / 720.);
    for c in [1. / 120., 1. / 24., 1. / 6., 0.5, 1., 1.] {
        p = _mm256_add_ps(_mm256_mul_ps(p, r), scale(c));
    }
    let two_n = _mm256_castsi256_ps(_mm256_slli_epi32::<23>(_mm256_add_epi32(
        n,
        _mm256_set1_epi32(127),
    )));
    _mm256_div_ps(a, _mm256_add_ps(scale(1.), _mm256_mul_ps(p, two_n)))
}

fn activate(values: &mut [f32]) {
    #[cfg(target_arch = "x86_64")]
    if std::is_x86_feature_detected!("avx2") {
        #[target_feature(enable = "avx2")]
        fn apply(rows: &mut [[f32; 8]]) {
            for row in rows {
                use std::arch::x86_64::*;
                unsafe {
                    let x = _mm256_loadu_ps(row.as_ptr());
                    _mm256_storeu_ps(row.as_mut_ptr(), gelu8(x));
                }
            }
        }
        let (rows, tail) = values.as_chunks_mut::<8>();
        unsafe { apply(rows) }
        return gelu(tail);
    }
    gelu(values);
}

const TILE: usize = 16;

fn fast_dense() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        std::is_x86_feature_detected!("fma")
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        false
    }
}

fn pack(weights: &[f32], width: usize) -> Vec<f32> {
    assert_eq!(width % TILE, 0);
    let mut packed = Vec::with_capacity(weights.len());
    for j in (0..width).step_by(TILE) {
        for row in weights.chunks_exact(width) {
            packed.extend_from_slice(&row[j..j + TILE]);
        }
    }
    packed
}

struct Dense {
    kernel: Vec<f32>,
    bias: Vec<f32>,
}

impl Dense {
    fn load(node: &Value, input: usize, output: usize) -> Option<Self> {
        let mut kernel = tensor(&node["kernel"], input * output)?;
        if fast_dense() {
            kernel = pack(&kernel, output);
        }
        Some(Self {
            kernel,
            bias: tensor(&node["bias"], output)?,
        })
    }

    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "fma")]
    fn project(&self, x: &[f32], y: &mut [f32]) {
        #[target_feature(enable = "fma")]
        fn block<const M: usize>(x: &[f32], tile: &[[f32; TILE]], y: &mut [f32], n: usize) {
            let k = tile.len();
            let rows: [_; M] = std::array::from_fn(|i| &x[i * k..][..k]);
            let mut sums = [[0f32; TILE]; M];
            for (t, weights) in tile.iter().enumerate() {
                for (sum, row) in sums.iter_mut().zip(rows) {
                    for (a, w) in sum.iter_mut().zip(weights) {
                        *a = row[t].mul_add(*w, *a);
                    }
                }
            }
            for (dst, sum) in y.chunks_mut(n).zip(sums) {
                for (value, delta) in dst[..TILE].iter_mut().zip(sum) {
                    *value += delta;
                }
            }
        }

        let n = self.bias.len();
        let k = self.kernel.len() / n;
        let m = x.len() / k;
        let weights = self.kernel.as_chunks::<TILE>().0;
        for (j, tile) in weights.chunks_exact(k).enumerate() {
            let mut i = 0;
            while i < m {
                let src = &x[i * k..];
                let dst = &mut y[i * n + j * TILE..];
                // Balance the final blocks to keep independent FMA chains busy.
                let left = m - i;
                let rows = left.div_ceil(left.div_ceil(6));
                match rows {
                    1 => block::<1>(src, tile, dst, n),
                    2 => block::<2>(src, tile, dst, n),
                    3 => block::<3>(src, tile, dst, n),
                    4 => block::<4>(src, tile, dst, n),
                    5 => block::<5>(src, tile, dst, n),
                    _ => block::<6>(src, tile, dst, n),
                }
                i += rows;
            }
        }
    }

    fn apply(&self, x: &[f32]) -> Vec<f32> {
        let n = self.bias.len();
        let k = self.kernel.len() / n;
        let m = x.len() / k;
        let mut y = self.bias.repeat(m);
        #[cfg(target_arch = "x86_64")]
        if fast_dense() {
            // The same runtime check selects this kernel layout at load time.
            unsafe { self.project(x, &mut y) }
            return y;
        }
        // Both tensors are contiguous row-major, with dimensions checked at load.
        unsafe {
            matrixmultiply::sgemm(
                m,
                k,
                n,
                1.,
                x.as_ptr(),
                k as isize,
                1,
                self.kernel.as_ptr(),
                n as isize,
                1,
                1.,
                y.as_mut_ptr(),
                n as isize,
                1,
            );
        }
        y
    }
}

struct Norm {
    scale: Vec<f32>,
    bias: Vec<f32>,
}

impl Norm {
    fn load(node: &Value) -> Option<Self> {
        let node = &node["LayerNorm"];
        Some(Self {
            scale: tensor(&node["scale"], D)?,
            bias: tensor(&node["bias"], D)?,
        })
    }

    fn apply(&self, x: &mut [f32]) {
        for row in x.as_chunks_mut::<D>().0 {
            let mean = row.iter().sum::<f32>() / D as f32;
            let std = (row.iter().map(|v| (v - mean) * (v - mean)).sum::<f32>() / D as f32 + 1e-12)
                .sqrt();
            for (j, v) in row.iter_mut().enumerate() {
                *v = (*v - mean) / std * self.scale[j] + self.bias[j];
            }
        }
    }
}

struct Residual {
    projection: Dense,
    norm: Norm,
}

impl Residual {
    fn load(node: &Value, input: usize) -> Option<Self> {
        Some(Self {
            projection: Dense::load(&node["dense"], input, D)?,
            norm: Norm::load(node)?,
        })
    }

    fn add(&self, x: &mut [f32], y: &[f32]) {
        for (value, extra) in x.iter_mut().zip(self.projection.apply(y)) {
            *value += extra;
        }
        self.norm.apply(x);
    }
}

struct Layer {
    q: Dense,
    k: Dense,
    v: Dense,
    attention: Residual,
    hidden: Dense,
    output: Residual,
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    assert_eq!(a.len(), b.len());
    let (left, a) = a.as_chunks::<8>();
    let (right, b) = b.as_chunks::<8>();
    let mut sums = [0.; 8];
    for (x, y) in left.iter().zip(right) {
        for i in 0..8 {
            sums[i] += x[i] * y[i];
        }
    }
    sums.into_iter().sum::<f32>() + a.iter().zip(b).map(|(x, y)| x * y).sum::<f32>()
}

fn attend(q: &[f32], k: &[f32], v: &[f32]) -> Vec<f32> {
    let mut output = vec![0.; q.len()];
    let mut weights = [0f32; 32];
    let weights = &mut weights[..k.len() / D];
    for (i, query) in q.as_chunks::<HEAD>().0.iter().enumerate() {
        let offset = i * HEAD % D;
        let row = |j: usize| j * D + offset..j * D + offset + HEAD;
        for (j, score) in weights.iter_mut().enumerate() {
            *score = dot(query, &k[row(j)]) * 0.125;
        }
        let peak = weights.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        let mut sum = 0.;
        for score in weights.iter_mut() {
            *score = (*score - peak).exp();
            sum += *score;
        }
        let joined = &mut output[i * HEAD..(i + 1) * HEAD];
        for (j, w) in weights.iter().enumerate() {
            for (y, value) in joined.iter_mut().zip(&v[row(j)]) {
                *y += value * (w / sum);
            }
        }
    }
    output
}

impl Layer {
    fn load(node: &Value) -> Option<Self> {
        let a = &node["attention"];
        let qkv = |s: &str| Dense::load(&a["self"][s], D, D);
        Some(Self {
            q: qkv("query")?,
            k: qkv("key")?,
            v: qkv("value")?,
            attention: Residual::load(&a["output"], D)?,
            hidden: Dense::load(&node["intermediate"]["dense"], D, 4 * D)?,
            output: Residual::load(&node["output"], 4 * D)?,
        })
    }

    fn run(&self, x: &mut Vec<f32>, mask: &[usize], split: Option<(usize, usize)>) {
        let k = self.k.apply(x);
        let v = self.v.apply(x);
        if !mask.is_empty() {
            *x = mask
                .iter()
                .flat_map(|i| x[i * D..(i + 1) * D].iter().copied())
                .collect();
        }
        let q = self.q.apply(x);
        let joined = if let Some((rows, first)) = split {
            let source = rows * D;
            let target = if mask.is_empty() { source } else { first * D };
            let mut y = attend(&q[..target], &k[..source], &v[..source]);
            y.extend(attend(&q[target..], &k[source..], &v[source..]));
            y
        } else {
            attend(&q, &k, &v)
        };
        self.attention.add(x, &joined);
        let mut y = self.hidden.apply(x);
        activate(&mut y);
        self.output.add(x, &y);
    }
}

type Hidden = Rc<Vec<f32>>;

pub(super) struct Model {
    predictions: RefCell<HashMap<Vec<usize>, Hidden>>,
    ids: HashMap<String, usize>,
    file: fs::File,
    offset: u64,
    position: Vec<f32>,
    norm: Norm,
    layers: Vec<Layer>,
    transform: Dense,
    head: Norm,
    bias: Vec<f32>,
}

fn confident(scores: &[f32]) -> bool {
    matches!(scores, [base, alt] if *alt >= 3.5 && alt - base >= 6.)
}

fn differences(base: &Choice, alt: &Choice, wide: bool) -> Option<Vec<usize>> {
    if !matches!(base.span, super::Span::Parsed(_))
        || !super::han(&base.text)
        || !super::han(&alt.text)
        || base.mode != alt.mode
        || base.text.len() != alt.text.len()
        || [base, alt].iter().any(|c| {
            c.alternate_split
                || c.shared
                || !c.corrected.is_empty()
                || !c.contextual.is_empty()
                || matches!(c.span, super::Span::Native(_))
        })
        || !super::preserves_markers(&base.text, &alt.text)
        || super::sentence::drops_phrase(&base.text, &alt.text)
    {
        return None;
    }
    let positions: Vec<_> = base
        .text
        .chars()
        .zip(alt.text.chars())
        .enumerate()
        .filter_map(|(i, (a, b))| (a != b).then_some(i))
        .collect();
    if positions.is_empty() || positions.len() > 5 {
        return None;
    }
    (is_local(&positions) || wide).then_some(positions)
}

fn is_local(positions: &[usize]) -> bool {
    matches!(positions, [_]) || matches!(positions, [a,b] if *a + 1 == *b)
}

fn mean(xs: &[f32]) -> f32 {
    xs.iter().sum::<f32>() / xs.len() as f32
}

fn supported_site(pos: &[usize], votes: u16, left: &[f32], right: &[f32]) -> Option<usize> {
    let gain = |i: usize| right[i] - left[i];
    (0..pos.len())
        .filter(|&i| {
            pos[i] < u16::BITS as usize
                && votes & (1 << pos[i]) != 0
                && right[i] >= 4.
                && gain(i) >= 4.
        })
        .max_by(|&a, &b| gain(a).total_cmp(&gain(b)))
        .map(|i| pos[i])
}

fn consensus(pos: &[usize], votes: u16, margin: f32, left: &[f32], right: &[f32]) -> bool {
    if !margin.is_finite()
        || margin < 0.3
        || !pos
            .iter()
            .all(|&j| j < u16::BITS as usize && votes & (1 << j) != 0)
    {
        return false;
    }
    if pos.len() == 1 {
        return margin >= 0.6 && right[0] >= 2.5 && right[0] - left[0] >= 1.;
    }
    mean(right) >= mean(left)
        && left
            .iter()
            .zip(right)
            .all(|(a, b)| *b >= 1. && b - a >= -1.5)
}

fn decide(choices: &mut Vec<Choice>, target: usize, pos: &[usize], logits: &[f32], margin: f32) {
    let (left, right) = logits.split_at(pos.len());
    let avg = [mean(left), mean(right)];
    let gain = avg[1] - avg[0];
    let consistent = left
        .iter()
        .zip(right)
        .all(|(a, b)| *b >= 2.5 && b - a >= if *a > 4. { 5. } else { 2. });
    if is_local(pos) {
        let agreement = margin >= 1.5
            && left
                .iter()
                .zip(right)
                .all(|(a, b)| *b >= 2.5 && b - a >= 1.);
        let strong = avg[1] >= 8. || avg[0] <= 0. && avg[1] >= 4.5;
        if agreement || confident(&avg) || margin >= 0.3 && strong && consistent && gain >= 4.5 {
            choices.swap(0, target);
        }
        return;
    }
    if margin >= 0.3 && consistent && gain >= 3.5 && avg[1] >= 3.5 {
        choices.swap(0, target);
        return;
    }

    let (base, alt) = (&choices[0], &choices[target]);
    let mut text = base.text.clone();
    let mut start = 0;
    for run in pos.chunk_by(|a, b| *a + 1 == *b) {
        let end = start + run.len();
        let score = mean(&right[start..end]);
        let gain = score - mean(&left[start..end]);
        if score >= 3.5 && gain >= 3.5 || score >= 6. && gain >= 1.5 {
            // Both complete hypotheses are aligned Han strings.
            let width = '字'.len_utf8();
            let range = run[0] * width..(run[0] + run.len()) * width;
            text.replace_range(range.clone(), &alt.text[range]);
        }
        start = end;
    }
    if choices.iter().any(|c| c.text == text)
        || !super::preserves_markers(&base.text, &text)
        || super::sentence::drops_phrase(&base.text, &text)
    {
        return;
    }
    let proposal = Choice::new(text, base.mode);
    let page = super::PAGE.min(choices.len());
    if let Some(slot) = (1..page).rev().find(|&i| {
        i != target
            && matches!(choices[i].span, super::Span::Parsed(_))
            && choices[i].corrected.is_empty()
    }) {
        let old = std::mem::replace(&mut choices[slot], proposal);
        choices.insert(page, old);
    } else {
        choices.insert(page, proposal);
    }
}

impl Model {
    pub fn load(folder: &Path) -> Option<Self> {
        let vocab = fs::read_to_string(folder.join("vocab.txt")).ok()?;
        if vocab.lines().count() != VOCAB {
            return None;
        }
        let ids = vocab
            .lines()
            .enumerate()
            .map(|(i, s)| (s.to_owned(), i))
            .collect();
        let mut file = fs::File::open(folder.join("flax_model.msgpack")).ok()?;
        let mut data = Vec::new();
        (&mut file).take(40 << 20).read_to_end(&mut data).ok()?;
        let mut tree = read_value_ref(&mut data.as_slice()).ok()?;
        let mut node = &mut tree;
        for key in ["bert", "embeddings", "word_embeddings", "embedding"] {
            let ValueRef::Map(map) = node else {
                return None;
            };
            node = &mut map.iter_mut().find(|(k, _)| *k == ValueRef::from(key))?.1;
        }
        let ValueRef::Ext(1, mut bytes) = std::mem::replace(node, ValueRef::Nil) else {
            return None;
        };
        let embed = read_value_ref(&mut bytes).ok()?;
        let ValueRef::Binary(values) = embed.index(2) else {
            return None;
        };
        if embed.index(1) != &ValueRef::from("float32") || values.len() != VOCAB * D * 4 {
            return None;
        }
        let offset = (values.as_ptr() as usize).checked_sub(data.as_ptr() as usize)? as u64;
        let root = tree.to_owned();
        drop(data);
        let bert = &root["bert"];
        let embed = &bert["embeddings"];
        let cls = &root["cls"]["predictions"];
        let segment = tensor(&embed["token_type_embeddings"]["embedding"], 2 * D)?;
        let mut position = tensor(&embed["position_embeddings"]["embedding"], 512 * D)?;
        position.truncate(32 * D);
        for (i, p) in position.iter_mut().enumerate() {
            *p += segment[i % D];
        }
        Some(Self {
            predictions: RefCell::default(),
            ids,
            position,
            file,
            offset,
            norm: Norm::load(embed)?,
            layers: (0..4)
                .map(|i| Layer::load(&bert["encoder"]["layer"][i.to_string().as_str()]))
                .collect::<Option<_>>()?,
            transform: Dense::load(&cls["transform"]["dense"], D, D)?,
            head: Norm::load(&cls["transform"])?,
            bias: tensor(&cls["bias"], VOCAB)?,
        })
    }

    pub fn clear(&self) {
        self.predictions.borrow_mut().clear();
    }

    fn logits<'a>(
        &self,
        prefix: &str,
        choices: impl IntoIterator<Item = &'a Choice>,
        positions: &[usize],
        next: Option<&[usize]>,
    ) -> Option<(Vec<f32>, Hidden)> {
        let mut choices = choices.into_iter().peekable();
        let prefix = tail(prefix, 12);
        let origin = prefix.chars().count();
        let start = (origin + positions[0]).saturating_sub(12);
        let end = origin + positions.last()? + 11;
        if end - start > 30 {
            return None;
        }
        let mask: Vec<_> = positions.iter().map(|p| origin + p - start + 1).collect();
        let mut tokens = vec![*self.ids.get("[CLS]")?];
        let unk = *self.ids.get("[UNK]")?;
        let id = |c: char| self.ids.get(c.encode_utf8(&mut [0; 4]) as &str).copied();
        for ch in prefix
            .chars()
            .chain(choices.peek()?.text.chars())
            .skip(start)
            .take(end - start)
        {
            tokens.push(id(ch).unwrap_or(unk));
        }
        tokens.push(*self.ids.get("[SEP]")?);
        let masked = *self.ids.get("[MASK]")?;
        let second = next
            .filter(|_| prefix.is_empty() && tokens.len() <= 11)
            .map(|positions| {
                let mut other = tokens.clone();
                for &i in positions {
                    other[i + 1] = masked;
                }
                (other, positions)
            });
        for &i in &mask {
            tokens[i] = masked;
        }
        let mut predictions = self.predictions.borrow_mut();
        if predictions.len() >= 64 {
            predictions.clear();
        }
        // Run two short, independent masks together. Each attention still
        // sees only its own sequence. The caller scores them in the same order.
        if let Some((other, positions)) = second
            && !predictions.contains_key(&tokens)
            && !predictions.contains_key(&other)
            && predictions.len() < 62
            && fast_dense()
        {
            let mut joined = tokens.clone();
            joined.extend(&other);
            let mut indices = mask.clone();
            indices.extend(positions.iter().map(|i| i + 1 + tokens.len()));
            if let Some(mut y) = self.predict(&joined, &indices, Some((tokens.len(), mask.len()))) {
                let right = y.split_off(mask.len() * D);
                predictions.insert(other, Rc::new(right));
                predictions.insert(tokens.clone(), Rc::new(y));
            }
        }
        use std::collections::hash_map::Entry;
        let y = match predictions.entry(tokens) {
            Entry::Occupied(e) => e.into_mut(),
            Entry::Vacant(e) => {
                let result = self.predict(e.key(), &mask, None)?;
                e.insert(Rc::new(result))
            }
        };
        let mut result = Vec::with_capacity(choices.size_hint().0 * positions.len());
        for choice in choices {
            for (&p, row) in positions.iter().zip(y.as_chunks::<D>().0) {
                result.push(self.score_char(choice.text.chars().nth(p)?, row)?);
            }
        }
        Some((result, y.clone()))
    }

    fn score_char(&self, ch: char, row: &[f32; D]) -> Option<f32> {
        let &i = self.ids.get(ch.encode_utf8(&mut [0; 4]) as &str)?;
        Some(dot(&self.word(i)?, row) + self.bias[i])
    }

    fn word(&self, i: usize) -> Option<[f32; D]> {
        let mut bytes = [0u8; D * 4];
        self.file
            .read_exact_at(&mut bytes, self.offset + (i * D * 4) as u64)
            .ok()?;
        Some(std::array::from_fn(|j| {
            f32::from_le_bytes(bytes.as_chunks::<4>().0[j])
        }))
    }

    fn predict(
        &self,
        tokens: &[usize],
        mask: &[usize],
        split: Option<(usize, usize)>,
    ) -> Option<Vec<f32>> {
        let mut x = Vec::with_capacity(tokens.len() * D);
        for (i, t) in tokens.iter().copied().enumerate() {
            let i = if let Some((n, _)) = split { i % n } else { i };
            x.extend(
                self.word(t)?
                    .iter()
                    .zip(&self.position[i * D..])
                    .map(|(a, b)| a + b),
            );
        }
        self.norm.apply(&mut x);
        for (i, layer) in self.layers.iter().enumerate() {
            layer.run(
                &mut x,
                if i + 1 == self.layers.len() {
                    mask
                } else {
                    &[]
                },
                split,
            );
        }
        let mut y = self.transform.apply(&x);
        activate(&mut y);
        self.head.apply(&mut y);
        Some(y)
    }

    pub(super) fn review(
        &self,
        choices: &mut Vec<Choice>,
        target: usize,
        margin: Option<f32>,
        hint: &str,
        decoder: &mut super::Decoder,
        votes: u16,
    ) -> bool {
        let (base, alt) = (&choices[0], &choices[target]);
        let Some(pos) = differences(base, alt, margin.is_some()) else {
            return false;
        };
        let margin = margin.unwrap_or_default();
        if margin < 0.3 && pos.len() > 2 {
            return false;
        }
        if let Some((pair, hidden)) = self.logits("", [base, alt], &pos, None) {
            let predicted = super::contrast::generate(&base.text, &alt.text, &pos, &pair, margin);
            let (left, right) = pair.split_at(pos.len());
            let common = supported_site(&pos, votes, left, right)
                .map(|j| {
                    let span = j * 3..j * 3 + 3;
                    let mut text = base.text.clone();
                    text.replace_range(span.clone(), &alt.text[span]);
                    text
                })
                .or_else(|| consensus(&pos, votes, margin, left, right).then(|| alt.text.clone()));
            let original = (common.is_some() || predicted.is_some()).then(|| base.text.clone());
            decide(choices, target, &pos, &pair, margin);
            if let (Some(text), Some(previous)) = (predicted, &original)
                && choices[0].text == *previous
            {
                super::contrast::choose(choices, text, hint, false);
            }
            super::contrast::expand(choices, hint, &pos, &pair, decoder, |i, ch| {
                self.score_char(ch, &hidden.as_chunks::<D>().0[i])
            });
            if let (Some(text), Some(previous)) = (common, original)
                && choices[0].text == previous
                && choices.iter().take(super::PAGE).any(|c| c.text == text)
                && super::preserves_markers(&previous, &text)
                && !super::sentence::drops_phrase(&previous, &text)
            {
                super::contrast::choose(choices, text, hint, false);
            }
            return left.iter().zip(right).all(|(a, b)| b >= a);
        }
        false
    }

    pub fn promote(&self, prefix: &str, choices: &mut Vec<Choice>, n: usize) {
        if prefix.is_empty() && n > 9
            || choices[0].alternate_split
            || !(2..=96).contains(&n)
            || n + prefix.chars().count() < 4
            || choices[0].text.chars().count() != n
        {
            return;
        }
        let base = &choices[0];
        let mut variants = vec![];
        if (4..=9).contains(&n) {
            let alternatives = &choices[1..choices.len().min(6)];
            for (index, item) in alternatives.iter().enumerate() {
                if item.alternate_split {
                    continue;
                }
                let mut offer = |text: String| {
                    if !choices
                        .iter()
                        .take(6)
                        .chain(&variants)
                        .any(|c| c.text == text)
                    {
                        variants.push(Choice::new(text, item.mode));
                    }
                };
                let len = item.text.chars().count();
                let pairs = base.text.chars().zip(item.text.chars());
                if len == 2 && pairs.clone().any(|(a, b)| a == b) {
                    offer(item.text.clone() + tail(&base.text, n - 2));
                } else if len == n && item.mode == base.mode {
                    for (pos, (a, b)) in pairs.enumerate() {
                        if a != b
                            && alternatives[index + 1..].iter().any(|other| {
                                !other.alternate_split
                                    && other.mode == base.mode
                                    && other.text.chars().count() == n
                                    && other.text.chars().nth(pos) == Some(b)
                            })
                        {
                            let mut chars: Vec<_> = base.text.chars().collect();
                            chars[pos] = b;
                            offer(chars.into_iter().collect());
                        }
                    }
                }
            }
        }
        let mut groups = Vec::<(Vec<usize>, Vec<Choice>)>::new();
        let guards = protected(&base.text);
        for item in variants.iter().chain(choices.iter().skip(1).take(4)) {
            if item.alternate_split
                || item.text.chars().count() != n
                || protected(&item.text) != guards
            {
                continue;
            }
            let positions: Vec<_> = base
                .text
                .chars()
                .zip(item.text.chars())
                .enumerate()
                .filter_map(|(i, (a, b))| (a != b).then_some(i))
                .collect();
            if positions.is_empty() || positions.last().unwrap() - positions[0] > 1 {
                continue;
            }
            if let Some((_, group)) = groups.iter_mut().find(|(p, _)| *p == positions) {
                group.push(item.clone());
            } else {
                groups.push((positions, vec![base.clone(), item.clone()]));
            }
        }
        let mut best = 0.;
        let mut winner = None;
        for (index, (positions, group)) in
            groups.iter().take(if n <= 9 { 2 } else { 1 }).enumerate()
        {
            let next = if index == 0 && n <= 9 {
                groups.get(1).map(|item| item.0.as_slice())
            } else {
                None
            };
            let Some((logits, _)) = self.logits(prefix, group, positions, next) else {
                continue;
            };
            let scores: Vec<_> = logits.chunks_exact(positions.len()).map(mean).collect();
            let (i, &score) = scores
                .iter()
                .enumerate()
                .max_by(|a, b| a.1.total_cmp(b.1))
                .unwrap();
            let gain = score - scores[0];
            let single = positions.len() == 1;
            let strong = score >= 7.
                || single
                    && score >= 3.5
                    && gain >= 3.2
                    && scores
                        .iter()
                        .enumerate()
                        .all(|(j, s)| i == j || score - s >= 1.6);
            if strong && gain > best && gain >= if single { 1.85 } else { 3.5 } {
                best = gain;
                winner = Some(group[i].clone());
                if best >= 6. {
                    break;
                }
            }
        }
        if let Some(top) = winner {
            choices.retain(|item| item.text != top.text);
            choices.insert(0, top);
        }
    }
}

#[test]
fn projection_handles_partial_tiles_and_bias() {
    let width = TILE * 2;
    let k = 64;
    let weights: Vec<_> = (0..k * width)
        .map(|i| ((i % 17) as f32 - 8.) / 17.)
        .collect();
    let layer = Dense {
        kernel: if fast_dense() {
            pack(&weights, width)
        } else {
            weights.clone()
        },
        bias: vec![0.5; width],
    };
    for m in 1..=32 {
        let input: Vec<_> = (0..m * k).map(|i| ((i % 23) as f32 - 11.) / 23.).collect();
        let values = layer.apply(&input);
        for (i, row) in input.chunks_exact(k).enumerate() {
            for j in 0..width {
                let actual = values[i * width + j];
                if fast_dense() {
                    let exact = row
                        .iter()
                        .zip(weights.chunks_exact(width))
                        .fold(0f32, |sum, (x, w)| x.mul_add(w[j], sum))
                        + 0.5;
                    assert_eq!(actual.to_bits(), exact.to_bits());
                }
                let expected = row
                    .iter()
                    .zip(weights.chunks_exact(width))
                    .map(|(x, w)| x * w[j])
                    .sum::<f32>()
                    + 0.5;
                assert!((actual - expected).abs() < 1e-5);
            }
        }
    }
}

#[test]
fn long_comparisons_need_one_local_unprotected_change() {
    let local_change = |base: &Choice, alt: &Choice| differences(base, alt, false);
    let pair = |s: &str| Choice::native(s.into(), super::Mode::Full, super::Span::Parsed(36));
    let base = pair("请把明天的会议时简发给我");
    let alt = pair("请把明天的会议时间发给我");
    assert_eq!(local_change(&base, &alt), Some(vec![8]));
    for text in [
        "请把明天的会议时简发给我",
        "请把明天的会议时间发给窝",
        "请把明天的会议时简发给我吧",
        "请把明天的会意时简发给你",
    ] {
        assert!(local_change(&base, &pair(text)).is_none());
    }
    for flag in 0..5 {
        let mut protected = alt.clone();
        match flag {
            0 => protected.corrected = "repair".into(),
            1 => protected.alternate_split = true,
            2 => protected.shared = true,
            3 => protected.contextual = "personal".into(),
            _ => protected.span = super::Span::Native(1),
        }
        assert!(local_change(&base, &protected).is_none());
        assert!(local_change(&protected, &base).is_none());
    }
    assert!(local_change(&Choice::new(base.text.clone(), base.mode), &alt).is_none());
    for (a, b) in [
        ("先不发文件", "先补发文件"),
        ("还有十公里", "还有是公里"),
        ("还有十公里", "还有十园里"),
    ] {
        assert!(local_change(&pair(a), &pair(b)).is_none());
    }
}

#[test]
fn activation_matches_scalar_and_handles_tails() {
    let mut a: Vec<_> = (-8000..=8000).map(|i| i as f32 / 1000.).collect();
    let mut b = a.clone();
    activate(&mut a);
    gelu(&mut b);
    assert!(a.into_iter().zip(b).all(|(x, y)| (x - y).abs() <= 1e-6));
}

#[test]
fn promotion_requires_a_strong_score_and_gap() {
    assert!(confident(&[-2.5, 3.5]));
    for scores in [[-8., 3.4], [5., 10.9], [5., 5.], [8., -5.], [0., f32::NAN]] {
        assert!(!confident(&scores));
    }
}

#[test]
fn dot_includes_short_vectors_and_tails() {
    let a: Vec<_> = (0..=D).map(|i| (i % 13) as f32).collect();
    for n in [0, 1, 7, 8, 9, HEAD, D, D + 1] {
        assert_eq!(
            dot(&a[..n], &a[..n]),
            a[..n].iter().map(|x| x * x).sum::<f32>()
        );
    }
}

#[cfg(test)]
fn sentence(text: &str) -> Choice {
    Choice::native(text.to_owned(), super::Mode::Full, super::Span::Parsed(32))
}

#[test]
fn keep_both_readings_when_only_one_span_is_supported() {
    let mut options = [
        "等你到了车站我在出门去接你",
        "等你到了车展我再出门去接你",
        "等你到了车站我在出门去接泥",
        "等你到了车站我在出门去接妳",
        "等你到了车站我在出门去解腻",
    ]
    .map(sentence)
    .to_vec();
    let (a, b) = (options[0].text.clone(), options[1].text.clone());
    decide(&mut options, 1, &[5, 7], &[7., 4., 2., 9.], 0.4);
    assert_eq!(options[0].text, a);
    assert_eq!(options[1].text, b);
    assert_eq!(options[4].text, "等你到了车站我再出门去接你");
    assert_eq!(options.len(), 6);
    decide(&mut options, 1, &[5, 7], &[7., 4., 2., 9.], 0.4);
    assert_eq!(options.len(), 6);
}

#[test]
fn a_strong_edit_cannot_override_a_weak_one() {
    let original = "莎拉夏天的时候派了那张山的照片";
    let mut options = vec![
        sentence(original),
        sentence("沙拉夏天的时候拍了那张山的照片"),
    ];
    decide(&mut options, 1, &[0, 7], &[5.8, 2.5, 7.4, 12.8], 2.0);
    assert_eq!(options[0].text, original);
}

#[test]
fn promote_only_when_both_decoders_support_the_whole_change() {
    for (gap, second, expected) in [(1.5, 4., 1), (1.4, 4., 0), (2., 3.5, 0)] {
        let mut choices = vec![sentence("大门观赏"), sentence("大门关上")];
        let target = choices[expected].text.clone();
        decide(&mut choices, 1, &[2, 3], &[3., 3., 4., second], gap);
        assert_eq!(choices[0].text, target);
    }
}

#[test]
fn a_single_site_needs_both_context_and_path_agreement() {
    let pick = |votes| supported_site(&[1, 3, 5, 8], votes, &[1., 4., -2., 0.], &[6., 7., 3., 7.]);
    assert_eq!(pick(0), None);
    assert_eq!(pick(0b10_1000), None);
    assert_eq!(pick(0b10_1010), Some(1));
    assert_eq!(pick(u16::MAX), Some(8));
}

#[test]
fn path_consensus_needs_each_position_and_context_support() {
    let both = (1 << 3) | (1 << 5);
    let supported = |votes, margin, right| consensus(&[3, 5], votes, margin, &[3., 4.], right);
    assert!(supported(both, 0.6, &[2., 6.]));
    assert!(!supported(1 << 3, 0.6, &[2., 6.]));
    assert!(!supported(both, f32::NAN, &[2., 6.]));
    assert!(!supported(both, 0.2, &[2., 6.]));
    assert!(!supported(both, 0.6, &[2., 4.]));
    assert!(!supported(both, 0.6, &[1., 9.]));
    assert!(consensus(&[3], both, 0.7, &[3.], &[5.]));
    assert!(!consensus(&[3], both, 0.7, &[4.5], &[5.]));
    assert!(!consensus(&[16], u16::MAX, 0.7, &[3.], &[5.]));
}
