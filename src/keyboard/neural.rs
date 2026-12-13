pub(super) mod step;

#[cfg(target_arch = "x86_64")]
fn accelerated() -> bool {
    is_x86_feature_detected!("avx2") && is_x86_feature_detected!("avxvnni")
}

use serde_json::Value;
use std::{collections::HashMap, fs::File, io::Read, path::Path};

struct Layers<'a> {
    header: Value,
    body: &'a [u8],
}
impl<'a> Layers<'a> {
    fn values(&self, key: &str) -> Option<&'a [u8]> {
        let info = &self.header[key]["data_offsets"];
        self.body
            .get(info[0].as_u64()? as usize..info[1].as_u64()? as usize)
    }
    fn floats(&self, key: &str) -> Option<Vec<f32>> {
        Some(
            self.values(key)?
                .as_chunks::<4>()
                .0
                .iter()
                .copied()
                .map(f32::from_le_bytes)
                .collect(),
        )
    }
    fn linear(&self, key: &str, k: usize) -> Option<Linear> {
        let weights = self.values(&format!("{key}.weight"))?;
        let scale = self.floats(&format!("{key}.weight.scale"))?;
        let bias = self
            .floats(&format!("{key}.bias"))
            .unwrap_or_else(|| vec![0.; scale.len()]);
        Some(Linear::new(weights, scale, bias, k))
    }
    fn norm(&self, key: &str) -> Option<Norm> {
        Some(Norm {
            scale: self.floats(&format!("{key}.weight"))?,
            bias: self.floats(&format!("{key}.bias"))?,
        })
    }
}
#[repr(C, align(32))]
struct Block([i8; 32]);

struct Linear {
    matrix: Vec<Block>,
    scale: Vec<f32>,
    bias: Vec<f32>,
    sums: Vec<i32>,
    offset: i32,
}
impl Linear {
    fn new(weights: &[u8], scale: Vec<f32>, bias: Vec<f32>, k: usize) -> Self {
        let n = scale.len();
        let mut matrix = Vec::with_capacity(weights.len() / 32);
        let mut sums = vec![0; n];
        for j in (0..n).step_by(16) {
            for p in (0..k).step_by(4) {
                for b in [j, j + 8] {
                    matrix.push(Block(std::array::from_fn(|i| {
                        let row = b + i / 4;
                        let w = weights[row * k + p + i % 4] as i8;
                        sums[row] += 127 * w as i32;
                        w
                    })))
                }
            }
        }
        Self {
            matrix,
            scale,
            bias,
            sums,
            offset: 0,
        }
    }
    fn activation(x: &[f32], k: usize) -> (Vec<i32>, Vec<f32>) {
        let mut packed = Vec::with_capacity(x.len() / 4);
        let mut scales = Vec::with_capacity(x.len() / k);
        for row in x.chunks_exact(k) {
            let max = row.iter().fold(1e-10_f32, |x, y| x.max(y.abs()));
            let quant = 127. / max;
            scales.push(quant.recip());
            for q in row.as_chunks::<4>().0 {
                packed.push(i32::from_ne_bytes(q.map(|v| (v * quant + 127.5) as u8)))
            }
        }
        (packed, scales)
    }
    fn run(&self, x: &[f32]) -> Vec<f32> {
        let mut y = Vec::new();
        self.append::<false>(x, &mut y);
        y
    }
    fn append<const GELU: bool>(&self, x: &[f32], out: &mut Vec<f32>) {
        let n = self.bias.len();
        let k = self.matrix.len() * 32 / n;
        if x.is_empty() {
            return;
        }
        let m = x.len() / k;
        let start = out.len();
        out.resize(start + m * n, 0.);

        #[cfg(target_arch = "x86_64")]
        // Both loaders require AVX-VNNI. Each input byte uses a zero point of 127.
        unsafe {
            let y = &mut out[start..];
            let (input, scale, correction) = self.pack::<GELU>(x, k);
            // Broadcast one packed word per row. For short batches, unroll K
            // instead of replaying the same input until all six rows are full.
            let done = m / 6 * 6;
            if done != 0 {
                self.proj::<6, 1>(&input, &scale[..done], &correction, y, k / 4)
            }
            let tail = &input[done * k / 4..];
            let scale = &scale[done..];
            let correction = &correction[done..];
            let dst = &mut y[done * n..];
            match m - done {
                1 if k.is_multiple_of(16) => self.proj::<1, 4>(tail, scale, correction, dst, k / 4),
                2 if k.is_multiple_of(8) => self.proj::<2, 2>(tail, scale, correction, dst, k / 4),
                3 if k.is_multiple_of(8) => self.proj::<3, 2>(tail, scale, correction, dst, k / 4),
                4 => self.proj::<4, 1>(tail, scale, correction, dst, k / 4),
                5 => self.proj::<5, 1>(tail, scale, correction, dst, k / 4),
                0 => (),
                _ => self.proj::<1, 1>(tail, scale, correction, dst, k / 4),
            }
        }
    }
    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2")]
    unsafe fn pack<const GELU: bool>(&self, x: &[f32], k: usize) -> (Vec<i32>, Vec<f32>, Vec<i32>) {
        use std::arch::x86_64::*;
        let mut input = vec![0i32; x.len() / 4];
        let mut scales = Vec::with_capacity(x.len() / k);
        let mut correction = Vec::with_capacity(x.len() / k);
        let mask = _mm256_set1_epi32(if GELU { -1 } else { i32::MAX });
        // AVX2 packs the 128-bit halves independently. Restore byte order.
        let order = _mm256_setr_epi32(0, 4, 1, 5, 2, 6, 3, 7);
        for (row, dst) in x.chunks_exact(k).zip(input.chunks_exact_mut(k / 4)) {
            let mut peak = [_mm256_set1_ps(1e-10); 4];
            for block in row.as_chunks::<32>().0 {
                for i in 0..4 {
                    let v = unsafe { _mm256_loadu_ps(block[i * 8..].as_ptr()) };
                    peak[i] = _mm256_max_ps(peak[i], _mm256_and_ps(v, _mm256_castsi256_ps(mask)));
                }
            }
            let peak = _mm256_max_ps(
                _mm256_max_ps(peak[0], peak[1]),
                _mm256_max_ps(peak[2], peak[3]),
            );
            let peak: [f32; 8] = unsafe { std::mem::transmute::<__m256, [f32; 8]>(peak) };
            let mut peak = peak.into_iter().fold(1e-10_f32, f32::max);
            // GELU is increasing on positive inputs and its negative lobe
            // has magnitude below 0.24. GELU(0.5) > 0.34, so one scalar
            // evaluation suffices to find the exact post-GELU scale.
            if !k.is_multiple_of(32) || (GELU && peak < 0.5) {
                let mut scratch;
                let values = if GELU {
                    scratch = row.to_vec();
                    super::semantic::gelu(&mut scratch);
                    &scratch
                } else {
                    row
                };
                let (packed, scale) = Self::activation(values, k);
                dst.copy_from_slice(&packed);
                scales.push(scale[0]);
                correction.push(
                    self.offset
                        * packed
                            .iter()
                            .flat_map(|p| p.to_ne_bytes())
                            .map(|a| i32::from(a) - 127)
                            .sum::<i32>(),
                );
                continue;
            }
            if GELU {
                super::semantic::gelu(std::slice::from_mut(&mut peak));
            }
            let q = 127. / peak;
            scales.push(q.recip());
            let mut sum = _mm256_setzero_si256();
            for (block, packed) in row
                .as_chunks::<32>()
                .0
                .iter()
                .zip(dst.as_chunks_mut::<8>().0)
            {
                let a: [_; 4] = std::array::from_fn(|i| {
                    let v = unsafe { _mm256_loadu_ps(block[i * 8..].as_ptr()) };
                    if GELU {
                        return unsafe { quantized_gelu(v, q) };
                    }
                    _mm256_cvttps_epi32(_mm256_add_ps(
                        _mm256_mul_ps(v, _mm256_set1_ps(q)),
                        _mm256_set1_ps(127.5),
                    ))
                });
                let lo = _mm256_packus_epi32(a[0], a[1]);
                let hi = _mm256_packus_epi32(a[2], a[3]);
                let bytes = _mm256_packus_epi16(lo, hi);
                sum = _mm256_add_epi32(sum, _mm256_sad_epu8(bytes, _mm256_setzero_si256()));
                *packed = unsafe {
                    std::mem::transmute::<__m256i, [i32; 8]>(_mm256_permutevar8x32_epi32(
                        bytes, order,
                    ))
                };
            }
            let sum: [i32; 8] = unsafe { std::mem::transmute::<__m256i, [i32; 8]>(sum) };
            correction.push((sum.iter().sum::<i32>() - 127 * k as i32) * self.offset);
        }
        (input, scales, correction)
    }
    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avxvnni")]
    unsafe fn proj<const M: usize, const U: usize>(
        &self,
        x: &[i32],
        scale: &[f32],
        adjust: &[i32],
        y: &mut [f32],
        k: usize,
    ) {
        use std::arch::x86_64::*;
        let n = self.bias.len();
        debug_assert_eq!(scale.len() % M, 0);
        debug_assert!(k.is_multiple_of(U));
        for (j, tile) in self.matrix.chunks_exact(2 * k).enumerate() {
            let start = j * 16;
            let factor = &self.scale[start..][..16];
            let correction = &self.sums[start..][..16];
            let bias = &self.bias[start..][..16];
            for lo in (0..scale.len()).step_by(M) {
                let rows: [&[i32]; M] = std::array::from_fn(|i| &x[(lo + i) * k..][..k]);
                let mut acc = [[[_mm256_setzero_si256(); 2]; M]; U];
                // Two adjacent eight-lane weights share one input word.
                for (t, weights) in tile
                    .as_chunks::<2>()
                    .0
                    .as_chunks::<U>()
                    .0
                    .iter()
                    .enumerate()
                {
                    for (r, (part, w)) in acc.iter_mut().zip(weights).enumerate() {
                        // Block has 32-byte alignment and 32 initialized bytes.
                        let a = unsafe { _mm256_load_si256(w[0].0.as_ptr().cast()) };
                        let b = unsafe { _mm256_load_si256(w[1].0.as_ptr().cast()) };
                        for (sum, row) in part.iter_mut().zip(&rows) {
                            let v = _mm256_set1_epi32(row[t * U + r]);
                            sum[0] = _mm256_dpbusd_avx_epi32(sum[0], v, a);
                            sum[1] = _mm256_dpbusd_avx_epi32(sum[1], v, b);
                        }
                    }
                }
                for i in 0..M {
                    let mut a = acc[0][i];
                    for part in &acc[1..] {
                        a[0] = _mm256_add_epi32(a[0], part[i][0]);
                        a[1] = _mm256_add_epi32(a[1], part[i][1]);
                    }
                    let dst = &mut y[(lo + i) * n + start..][..16];
                    let col: [i32; 16] =
                        unsafe { std::mem::transmute::<[__m256i; 2], [i32; 16]>(a) };
                    let u = scale[lo + i];
                    let delta = adjust[lo + i];
                    for c in 0..16 {
                        dst[c] =
                            ((col[c] - correction[c] + delta) as f32) * u * factor[c] + bias[c];
                    }
                }
            }
        }
    }
    fn get(&self, token: usize, i: usize) -> f32 {
        let k = self.matrix.len() * 32 / self.scale.len();
        let idx = (token / 16) * (k / 2) + (i / 4) * 2 + token % 16 / 8;
        self.matrix[idx].0[token % 8 * 4 + i % 4] as f32 * self.scale[token]
    }
}
struct Norm {
    scale: Vec<f32>,
    bias: Vec<f32>,
}
impl Norm {
    fn run(&self, x: &[f32]) -> Vec<f32> {
        let mut y = vec![0.; x.len()];
        let k = self.scale.len();
        for (row, dst) in x.chunks_exact(k).zip(y.chunks_exact_mut(k)) {
            let mean = row.iter().sum::<f32>() / k as f32;
            let var = row.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / k as f32;
            let s = (var + 1e-5).sqrt().recip();
            for (((a, &v), &scale), &bias) in
                dst.iter_mut().zip(row).zip(&self.scale).zip(&self.bias)
            {
                *a = (v - mean) * s * scale + bias;
            }
        }
        y
    }
}
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn quantized_gelu(a: std::arch::x86_64::__m256, q: f32) -> std::arch::x86_64::__m256i {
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
    let y = _mm256_div_ps(a, _mm256_add_ps(scale(1.), _mm256_mul_ps(p, two_n)));

    // Recompute near byte boundaries with the original scalar tanh.
    // The guard is measured in output bytes, after scaling.
    let b = _mm256_add_ps(_mm256_mul_ps(y, scale(q)), scale(127.5));
    let error = _mm256_sub_ps(
        b,
        _mm256_round_ps::<{ _MM_FROUND_TO_NEAREST_INT | _MM_FROUND_NO_EXC }>(b),
    );
    let abs = _mm256_andnot_ps(scale(-0.), error);
    let check = _mm256_cmp_ps::<_CMP_LE_OQ>(abs, scale(0.0005));
    let mut mask = _mm256_movemask_ps(check) as u32;
    let packed = _mm256_cvttps_epi32(b);
    if mask == 0 {
        return packed;
    }
    let input = unsafe { std::mem::transmute::<__m256, [f32; 8]>(a) };
    let mut result = unsafe { std::mem::transmute::<__m256i, [i32; 8]>(packed) };
    while mask != 0 {
        let i = mask.trailing_zeros() as usize;
        let mut lane = [input[i]];
        super::semantic::gelu(&mut lane);
        result[i] = (lane[0] * q + 127.5) as i32;
        mask &= mask - 1;
    }
    unsafe { std::mem::transmute::<[i32; 8], __m256i>(result) }
}
struct Layer {
    ln1: Norm,
    qkv: Linear,
    proj: Linear,
    ln2: Norm,
    fc: Linear,
    out: Linear,
}
impl Layer {
    fn apply(&self, x: &mut [f32], paths: &[Vec<usize>], width: usize, h: usize) {
        self.append(x, paths, width, h, &mut Vec::new());
    }
    fn append(
        &self,
        x: &mut [f32],
        paths: &[Vec<usize>],
        width: usize,
        h: usize,
        kv: &mut Vec<f32>,
    ) {
        let qkv = self.qkv.run(&self.ln1.run(x));
        kv.reserve(2 * x.len());
        for row in qkv.chunks_exact(3 * width) {
            kv.extend_from_slice(&row[width..]);
        }
        let mut y = vec![0f32; x.len()];
        let factor = (h as f32).sqrt().recip();
        let mut scores = Vec::with_capacity(48);
        for (p, path) in paths.iter().enumerate() {
            for offset in (0..width).step_by(h) {
                scores.clear();
                let q = &qkv[3 * p * width + offset..][..h];
                let v = &mut y[p * width + offset..][..h];
                for &j in path {
                    let k = &kv[2 * j * width + offset..][..h];
                    scores.push(q.iter().zip(k).map(|(a, b)| a * b).sum::<f32>() * factor);
                }
                let z = logsumexp(&scores);
                for (&score, &j) in scores.iter().zip(path) {
                    let prob = (score - z).exp();
                    for (dst, w) in v.iter_mut().zip(&kv[(2 * j + 1) * width + offset..]) {
                        *dst += prob * w;
                    }
                }
            }
        }
        for (a, b) in x.iter_mut().zip(self.proj.run(&y)) {
            *a += b;
        }
        let hidden = self.fc.run(&self.ln2.run(x));
        y.clear();
        self.out.append::<true>(&hidden, &mut y);
        for (a, b) in x.iter_mut().zip(y) {
            *a += b;
        }
    }
}
fn logsumexp(x: &[f32]) -> f32 {
    let max = x.iter().fold(f32::NEG_INFINITY, |a, &b| a.max(b));
    max + x.iter().map(|v| (v - max).exp()).sum::<f32>().ln()
}
pub struct Neural {
    ids: HashMap<char, usize>,
    position: Vec<f32>,
    layers: Vec<Layer>,
    norm: Norm,
    embed: Linear,
    width: usize,
    head: usize,
}
impl Neural {
    pub fn load(file: &Path) -> Option<Self> {
        #[cfg(target_arch = "x86_64")]
        let supported = accelerated();
        #[cfg(not(target_arch = "x86_64"))]
        let supported = false;
        if !supported || !file.is_file() || file.metadata().ok()?.len() != 25_480_184 {
            return None;
        }
        let mut data = Vec::new();
        File::open(file)
            .ok()?
            .take(26_000_000)
            .read_to_end(&mut data)
            .ok()?;
        let hash = glib::compute_checksum_for_data(glib::ChecksumType::Sha256, &data)?;
        if hash.as_str() != "0a6ecba69bf1d39c7eb49549c716477dd6c03fdf05757773e1f50435262fb469" {
            return None;
        }
        let size = u64::from_le_bytes(data[..8].try_into().ok()?) as usize;
        let (header, body) = data[8..].split_at(size);
        let l = Layers {
            header: serde_json::from_slice(header).ok()?,
            body,
        };
        let meta = &l.header["__metadata__"];
        let cfg: Value = serde_json::from_str(meta["config"].as_str()?).ok()?;
        let vocab: Vec<String> = serde_json::from_str(meta["vocab"].as_str()?).ok()?;
        let ids = vocab
            .iter()
            .enumerate()
            .skip(3)
            .filter_map(|(i, s)| Some((s.chars().next()?, i)))
            .collect();
        let width = cfg["n_embd"].as_u64()? as usize;
        let head = width / cfg["n_head"].as_u64()? as usize;
        let mut layers = Vec::new();
        for i in 0..cfg["n_layer"].as_u64()? {
            let b = format!("blocks.{i}");
            layers.push(Layer {
                ln1: l.norm(&format!("{b}.ln1"))?,
                ln2: l.norm(&format!("{b}.ln2"))?,
                qkv: l.linear(&format!("{b}.qkv"), width)?,
                proj: l.linear(&format!("{b}.proj"), width)?,
                fc: l.linear(&format!("{b}.fc"), width)?,
                out: l.linear(&format!("{b}.out"), width * 4)?,
            });
        }
        Some(Self {
            ids,
            position: l.floats("pos.weight")?,
            layers,
            norm: l.norm("ln_f")?,
            embed: l.linear("tok", width)?,
            width,
            head,
        })
    }
    fn score(&self, prefix: &str, words: &[&str]) -> Option<Vec<f32>> {
        let n = words.first()?.chars().count();
        if n == 0 {
            return None;
        }
        let width = self.width;
        let vocab = self.embed.bias.len();
        // Evaluate each shared prefix only once, with attention confined to its own ancestors.
        let mut nodes = HashMap::new();
        let mut x = Vec::new();
        let mut paths = vec![];
        let mut terms = vec![];
        let mut records = vec![];
        let start = prefix.chars().count();
        if n + start > self.position.len() / width {
            return None;
        }
        for word in words {
            let mut path = vec![];
            let mut p = usize::MAX;
            let mut ids = vec![];
            for (j, token) in std::iter::once(2)
                .chain(
                    prefix
                        .chars()
                        .chain(word.chars())
                        .map(|c| self.ids.get(&c).copied().unwrap_or(1)),
                )
                .enumerate()
            {
                if j > start {
                    ids.push((p - start, token))
                }
                if j == start + n {
                    break;
                }
                p = *nodes.entry((p, token)).or_insert_with(|| {
                    let id = paths.len();
                    for k in 0..width {
                        x.push(self.position[j * width + k] + self.embed.get(token, k));
                    }
                    let mut copy = path.clone();
                    copy.push(id);
                    paths.push(copy);
                    id
                });
                path.push(p)
            }
            terms.push(ids)
        }
        for layer in &self.layers {
            layer.apply(&mut x, &paths, width, self.head);
        }
        let logits = self.embed.run(&self.norm.run(&x[start * width..]));
        let norm: Vec<_> = logits.chunks_exact(vocab).map(logsumexp).collect();
        for row in terms {
            records.push(
                row.iter()
                    .map(|&(p, t)| logits[p * vocab + t] - norm[p])
                    .sum::<f32>(),
            );
        }
        Some(records)
    }
}

impl Neural {
    pub fn promote(&self, prefix: &str, choices: &mut [super::Choice], n: usize) {
        if !(5..=12).contains(&n) || choices.len() < 2 || choices[0].text.chars().count() != n {
            return;
        }
        let words = choices
            .iter()
            .take(11)
            .take_while(|c| c.text.chars().count() == n && super::han(&c.text))
            .map(|c| c.text.as_str())
            .collect::<Vec<_>>();
        if words.len() < 2
            || words
                .iter()
                .any(|w| w.chars().any(|c| !self.ids.contains_key(&c)))
        {
            return;
        }
        let Some(mut scores) = self.score(super::tail(prefix, 8), &words) else {
            return;
        };
        let guard = super::protected(words[0]);
        for (i, s) in scores.iter_mut().enumerate() {
            *s -= (i as f32 + 1.).ln() * 1.2;
        }
        let mut idx: Vec<_> = (0..words.len()).collect();
        idx.sort_by(|a, b| scores[*b].total_cmp(&scores[*a]));
        if super::protected(words[idx[0]]) != guard || scores[idx[0]] - scores[0] < 0.25 {
            idx.retain(|&x| x != 0);
            idx.insert(0, 0);
        }
        let ranked = idx
            .into_iter()
            .map(|i| choices[i].clone())
            .collect::<Vec<_>>();
        choices[..ranked.len()].clone_from_slice(&ranked);
    }
}

#[test]
#[cfg(target_arch = "x86_64")]
fn packed_projection_handles_partial_tiles() {
    if !accelerated() {
        return;
    }
    let w = (0..32 * 8).map(|i| i as u8).collect::<Vec<_>>();
    let layer = Linear::new(&w, vec![0.25; 32], vec![1.0; 32], 8);
    let row = [-127., -7., 0., 1., 2., 5., 77., 127.];
    let input = row.repeat(7);
    for projected in layer.run(&input).as_chunks::<32>().0 {
        for (j, y) in projected.iter().enumerate() {
            let expected = row
                .iter()
                .enumerate()
                .fold(1., |sum, (i, x)| sum + x * layer.get(j, i));
            assert_eq!(*y, expected);
        }
    }
}

#[test]
fn refuses_unknown_weights() {
    let file = tempfile::NamedTempFile::new().unwrap();
    file.as_file().set_len(25_480_184).unwrap();
    assert!(Neural::load(file.path()).is_none());
}

#[test]
#[cfg(target_arch = "x86_64")]
fn fused_projection_matches_scalar_quantization() {
    if !accelerated() {
        return;
    }
    for k in [8, 256, 1024] {
        let weights = (0..k * 16)
            .map(|i| (i * 17 + 31 + i / k * 7) as u8)
            .collect::<Vec<_>>();
        let mut layer = Linear::new(&weights, vec![0.25; 16], vec![1.; 16], k);
        layer.offset = -13;
        let x = (0..k * 13)
            .map(|i| match i / k {
                0 => 0.,
                1 => -(i as f32) / k as f32,
                _ => ((i * 1733 % 4201) as f32 - 2301.) / 423.,
            })
            .collect::<Vec<_>>();
        let mut reference = x.clone();
        super::semantic::gelu(&mut reference);
        let (packed, scale) = Linear::activation(&reference, k);
        let mut expected = vec![99.];
        for (row, &q) in packed.chunks_exact(k / 4).zip(&scale) {
            for w in weights.chunks_exact(k) {
                let dot = row
                    .iter()
                    .flat_map(|v| v.to_ne_bytes())
                    .zip(w)
                    .map(|(a, &b)| (i32::from(a) - 127) * (i32::from(b as i8) + layer.offset))
                    .sum::<i32>();
                expected.push(dot as f32 * q * 0.25 + 1.);
            }
        }
        for count in 0..=13 {
            let mut y = vec![99.];
            layer.append::<true>(&x[..count * k], &mut y);
            assert_eq!(y, expected[..1 + count * 16]);
        }
    }
}
