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
struct Linear {
    matrix: Vec<[i8; 32]>,
    scale: Vec<f32>,
    bias: Vec<f32>,
    sums: Vec<i32>,
}
impl Linear {
    fn new(weights: &[u8], scale: Vec<f32>, bias: Vec<f32>, k: usize) -> Self {
        let n = scale.len();
        let mut matrix = Vec::with_capacity(weights.len() / 32);
        let mut sums = vec![0; n];
        for j in (0..n).step_by(16) {
            for p in (0..k).step_by(4) {
                for b in [j, j + 8] {
                    matrix.push(std::array::from_fn(|i| {
                        let row = b + i / 4;
                        let w = weights[row * k + p + i % 4] as i8;
                        sums[row] += 127 * w as i32;
                        w
                    }))
                }
            }
        }
        Self {
            matrix,
            scale,
            bias,
            sums,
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
        let n = self.bias.len();
        let k = self.matrix.len() * 32 / n;
        let m = x.len() / k;
        let (input, scale) = Self::activation(x, k);
        let mut y = vec![0.; m * n];
        #[cfg(target_arch = "x86_64")]
        // Loading is gated on AVX-VNNI. Matrix tiles are eight adjacent packed dot products.
        unsafe {
            self.proj::<6>(&input, &scale, &mut y)
        }
        y
    }
    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avxvnni")]
    unsafe fn proj<const M: usize>(&self, x: &[i32], scale: &[f32], y: &mut [f32]) {
        use std::arch::x86_64::*;
        let n = self.bias.len();
        let k = x.len() / scale.len();
        for (j, tile) in self.matrix.chunks_exact(2 * k).enumerate() {
            for lo in (0..scale.len()).step_by(M) {
                let rows: [&[i32]; M] =
                    std::array::from_fn(|i| &x[(lo + i).min(scale.len() - 1) * k..]);
                let mut acc = [[_mm256_setzero_si256(); 2]; M];
                for (t, w) in tile.as_chunks::<2>().0.iter().enumerate() {
                    let a = unsafe { _mm256_loadu_si256(w[0].as_ptr().cast()) };
                    let b = unsafe { _mm256_loadu_si256(w[1].as_ptr().cast()) };
                    for (sum, row) in acc.iter_mut().zip(rows) {
                        let v = _mm256_set1_epi32(row[t]);
                        sum[0] = _mm256_dpbusd_avx_epi32(sum[0], v, a);
                        sum[1] = _mm256_dpbusd_avx_epi32(sum[1], v, b);
                    }
                }
                for (i, a) in acc.iter().take(scale.len() - lo).enumerate() {
                    let start = j * 16;
                    let dst = &mut y[(lo + i) * n + start..][..16];
                    let col: [i32; 16] = unsafe { std::mem::transmute(*a) };
                    let u = scale[lo + i];
                    let factor = &self.scale[start..][..16];
                    let correction = &self.sums[start..][..16];
                    let bias = &self.bias[start..][..16];
                    for c in 0..16 {
                        dst[c] = ((col[c] - correction[c]) as f32) * u * factor[c] + bias[c];
                    }
                }
            }
        }
    }
    fn get(&self, token: usize, i: usize) -> f32 {
        let k = self.matrix.len() * 32 / self.scale.len();
        let idx = (token / 16) * (k / 2) + (i / 4) * 2 + token % 16 / 8;
        self.matrix[idx][token % 8 * 4 + i % 4] as f32 * self.scale[token]
    }
}
struct Norm {
    scale: Vec<f32>,
    bias: Vec<f32>,
}
impl Norm {
    fn run(&self, x: &[f32]) -> Vec<f32> {
        let mut y = Vec::with_capacity(x.len());
        let k = self.scale.len();
        for row in x.chunks_exact(k) {
            let mean = row.iter().sum::<f32>() / k as f32;
            let var = row.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / k as f32;
            let s = (var + 1e-5).sqrt().recip();
            for (i, v) in row.iter().enumerate() {
                y.push((v - mean) * s * self.scale[i] + self.bias[i])
            }
        }
        y
    }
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
        let qkv = self.qkv.run(&self.ln1.run(x));
        let mut y = vec![0f32; x.len()];
        let factor = (h as f32).sqrt().recip();
        let mut scores = Vec::with_capacity(48);
        for (p, path) in paths.iter().enumerate() {
            for offset in (0..width).step_by(h) {
                scores.clear();
                let q = &qkv[3 * p * width + offset..][..h];
                let v = &mut y[p * width + offset..][..h];
                for &j in path {
                    let k = &qkv[(3 * j + 1) * width + offset..][..h];
                    scores.push(q.iter().zip(k).map(|(a, b)| a * b).sum::<f32>() * factor);
                }
                let z = logsumexp(&scores);
                for (&score, &j) in scores.iter().zip(path) {
                    let prob = (score - z).exp();
                    for (dst, w) in v.iter_mut().zip(&qkv[(3 * j + 2) * width + offset..]) {
                        *dst += prob * w;
                    }
                }
            }
        }
        for (a, b) in x.iter_mut().zip(self.proj.run(&y)) {
            *a += b;
        }
        let mut hidden = self.fc.run(&self.ln2.run(x));
        super::semantic::gelu(&mut hidden);
        for (a, b) in x.iter_mut().zip(self.out.run(&hidden)) {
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
        let supported = is_x86_feature_detected!("avxvnni");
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
    if !is_x86_feature_detected!("avxvnni") {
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
