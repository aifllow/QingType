use serde::{Deserialize, Serialize};

pub const D: usize = 16;
pub const MAX: usize = 16;
pub type Row = [f32; D];
pub type Matrix = [Row; D];

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Block {
    pub query: Matrix,
    pub value: Matrix,
    pub ff: Matrix,
    pub read: Row,
}
pub fn dot(a: &Row, b: &Row) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}
fn project(w: &Matrix, x: &Row) -> Row {
    std::array::from_fn(|i| dot(&w[i], x))
}
pub fn add(out: &mut Row, x: &Row, k: f32) {
    for (a, b) in out.iter_mut().zip(x) {
        *a += b * k
    }
}
pub fn softmax(s: &mut [f32]) {
    let peak = s.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let mut sum = 0.;
    for x in s.iter_mut() {
        *x = (*x - peak).exp();
        sum += *x;
    }
    for x in s {
        *x /= sum;
    }
}
#[derive(Default)]
pub struct State {
    pub attn: [[f32; MAX]; MAX],
    pub context: [Row; MAX],
    pub norm: [Row; MAX],
    pub scale: [f32; MAX],
    pub hidden: [Row; MAX],
}

impl Block {
    pub fn cross(&self, x: &[Row], context: &[Row], state: &mut State) -> f32 {
        let mut sum = 0.;
        for (i, token) in x.iter().enumerate() {
            let q = project(&self.query, token);
            let attn = &mut state.attn[i][..context.len()];
            for (p, key) in attn.iter_mut().zip(context) {
                *p = dot(&q, key) * 0.25
            }
            softmax(attn);
            let mut ctx = [0.; D];
            for (p, v) in attn.iter().zip(context) {
                add(&mut ctx, v, *p)
            }
            state.context[i] = ctx;
            let mut residual = project(&self.value, &ctx);
            add(&mut residual, token, 1.);
            let scale = (dot(&residual, &residual) / D as f32 + 1e-5).sqrt().recip();
            let norm = residual.map(|a| a * scale);
            state.norm[i] = norm;
            state.scale[i] = scale;
            let hidden = project(&self.ff, &norm).map(|a| a.max(0.));
            state.hidden[i] = hidden;
            sum += dot(&self.read, &hidden) + dot(&self.read, &norm);
        }
        sum
    }
}
pub fn sites(n: usize, margin: f32, pos: &[usize], a: &[f32], b: &[f32]) -> Vec<[Row; 2]> {
    pos.iter()
        .enumerate()
        .map(|(k, &j)| {
            let left = k > 0 && pos[k - 1] + 1 == j;
            let right = pos.get(k + 1) == Some(&(j + 1));
            let x = a[k].clamp(-12., 16.) / 8.;
            let y = b[k].clamp(-12., 16.) / 8.;
            let m = margin.min(2.) / 2.;
            let at = j as f32 / (n - 1) as f32;
            let row = |p: f32, q: f32, s: f32| {
                [
                    1.,
                    p,
                    q,
                    p - q,
                    s,
                    s * m,
                    m,
                    at,
                    (j == 0) as u8 as f32,
                    (j + 1 == n) as u8 as f32,
                    left as u8 as f32,
                    right as u8 as f32,
                    n as f32 / 16.,
                    pos.len() as f32 / 5.,
                    (p - q).abs(),
                    p.max(q),
                ]
            };
            [row(x, y, -1.), row(y, x, 1.)]
        })
        .collect()
}
