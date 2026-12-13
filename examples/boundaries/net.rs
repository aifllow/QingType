pub const E: usize = 6;
pub const D: usize = 4 * E;
pub const H: usize = 32;
pub const R: usize = 12;
pub const W: usize = 2 * R + 1;
pub const C: usize = 4;
pub const VOCAB: usize = 0xa000 - 0x4e00 + 5;
pub type VecD = [f32; D];
pub type Table = [[f32; D]; D];
pub type Embed = [f32; E];
pub type Probs = [f32; C];
#[derive(Default, Clone)]
pub struct Layer {
    pub query: Table,
    pub value: Table,
    pub pos: [f32; W],
    pub hidden: [VecD; H],
    pub bias: [f32; H],
    pub out: [[f32; H]; C],
    pub prior: Probs,
}
#[derive(Default, Clone)]
pub struct Model {
    pub table: Vec<Embed>,
    pub block: Layer,
}
#[derive(Default, Clone)]
pub struct Token {
    pub input: VecD,
    pub attention: [f32; W],
    pub mean: VecD,
    pub norm: VecD,
    pub scale: f32,
    pub activation: [f32; H],
    pub prob: Probs,
}
pub fn id(c: char) -> usize {
    match c {
        '一'..='鿿' => c as usize - 0x4e00 + 5,
        '0'..='9' => 1,
        'a'..='z' | 'A'..='Z' => 2,
        _ => 3,
    }
}
#[inline]
pub fn add<const N: usize>(x: &mut [f32; N], y: &[f32; N], a: f32) {
    for i in 0..N {
        x[i] += a * y[i]
    }
}
#[inline]
pub fn dot<const N: usize>(x: &[f32; N], y: &[f32; N]) -> f32 {
    x.iter().zip(y).map(|(a, b)| a * b).sum()
}
fn norm(xs: &mut [f32]) {
    let hi = xs.iter().fold(f32::NEG_INFINITY, |a, b| a.max(*b));
    let mut z = 0.;
    for x in &mut *xs {
        *x = (*x - hi).exp();
        z += *x
    }
    for x in xs {
        *x /= z
    }
}
pub fn range(i: usize, n: usize) -> std::ops::Range<usize> {
    i.saturating_sub(R)..(i + R + 1).min(n)
}
pub fn apply(m: &Table, x: &VecD) -> VecD {
    std::array::from_fn(|i| dot(&m[i], x))
}
pub const FACTOR: f32 = 1.0 / 4.898_979_7;
impl Model {
    pub fn forward(&self, ids: &[usize], state: &mut [Token]) {
        let m = &self.block;
        let len = ids.len() - 3;
        for (i, t) in state.iter_mut().enumerate() {
            for (k, chunk) in t.input.as_chunks_mut::<E>().0.iter_mut().enumerate() {
                *chunk = self.table[ids[i + k]]
            }
        }
        for i in 0..len {
            let q = apply(&m.query, &state[i].input);
            let mut a = [0.; W];
            let window = range(i, len);
            for j in window.clone() {
                let k = j + R - i;
                a[k] = FACTOR * dot(&q, &state[j].input) + m.pos[k];
            }
            norm(&mut a[window.start + R - i..window.end + R - i]);
            let mut mean = [0.; D];
            for j in window {
                add(&mut mean, &state[j].input, a[j + R - i])
            }
            let t = &mut state[i];
            t.attention = a;
            t.mean = mean;
            let mut h = apply(&m.value, &mean);
            add(&mut h, &t.input, 1.);
            t.scale = (dot(&h, &h) / D as f32 + 1e-5).sqrt().recip();
            t.norm = h.map(|v| v * t.scale);
            t.activation =
                std::array::from_fn(|k| (dot(&m.hidden[k], &t.norm) + m.bias[k]).max(0.));
            t.prob = std::array::from_fn(|k| dot(&m.out[k], &t.activation) + m.prior[k]);
            norm(&mut t.prob);
        }
    }
}
impl Layer {
    pub fn params(&mut self) -> impl Iterator<Item = &mut f32> {
        self.query
            .iter_mut()
            .chain(&mut self.value)
            .chain(&mut self.hidden)
            .flatten()
            .chain(&mut self.pos)
            .chain(&mut self.bias)
            .chain(self.out.iter_mut().flatten())
            .chain(&mut self.prior)
    }
}
impl Model {
    pub fn empty() -> Self {
        Self {
            table: vec![[0.; E]; VOCAB],
            ..Default::default()
        }
    }
    pub fn params(&mut self) -> impl Iterator<Item = &mut f32> {
        self.table.iter_mut().flatten().chain(self.block.params())
    }
}
