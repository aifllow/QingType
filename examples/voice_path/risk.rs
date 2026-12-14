// Inclusive frames, reference membership, edit penalty and unnormalized score.
pub type Observation = (u32, u32, bool, f64, f64);
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

pub fn objective(arcs: &[Observation], likelihood: f64) -> Result<(f64, Vec<f64>)> {
    let n = arcs.len();
    if n > 192 || !arcs.is_sorted_by_key(|a| a.1) || !(0.0..=1.).contains(&likelihood) {
        return Err("无效候选图或权重".into());
    }
    let mut log_z = vec![0.; n + 1];
    let mut risk = vec![0.; n + 1];
    let mut steps = Vec::with_capacity(n);
    let mut last = None;
    let mut cost = 0.;
    for (i, &(start, end, hit, weight, score)) in arcs.iter().enumerate() {
        if start > end
            || !(0.0..=100.).contains(&weight)
            || score.abs() > 1000.
            || !score.is_finite()
        {
            return Err("无效时间或分数".into());
        }
        let prev = arcs[..i].partition_point(|b| b.1 < start);
        if hit {
            if last.is_some_and(|t| t >= start) {
                return Err("参考词区间重叠".into());
            }
            last = Some(end);
            cost += weight - likelihood * score;
        }
        let skip = log_z[i];
        let take = log_z[prev] + score;
        log_z[i + 1] = skip.max(take) + (-(take - skip).abs()).exp().ln_1p();
        let q = (take - log_z[i + 1]).exp();
        let delta = risk[prev] - risk[i] + if hit { -weight } else { weight };
        risk[i + 1] = risk[i] + q * delta;
        steps.push((prev, q, delta));
    }
    let mut dz = vec![0.; n + 1];
    let mut dr = dz.clone();
    dz[n] = likelihood;
    dr[n] = 1.;
    let mut grad = vec![0.; n];
    for (i, (prev, q, delta)) in steps.into_iter().enumerate().rev() {
        let g = q * (dz[i + 1] + (1. - q) * delta * dr[i + 1]);
        dz[prev] += g;
        dz[i] += dz[i + 1] - g;
        dr[prev] += q * dr[i + 1];
        dr[i] += (1. - q) * dr[i + 1];
        grad[i] = g - if arcs[i].2 { likelihood } else { 0. };
    }
    Ok((cost + risk[n] + likelihood * log_z[n], grad))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enumerate(arcs: &[Observation], alpha: f64) -> f64 {
        let mut z = 0.;
        let mut sum = 0.;
        'paths: for mask in 0..1 << arcs.len() {
            let mut last = None;
            let (mut score, mut penalty) = (0., 0.);
            for (i, &(l, r, label, weight, logit)) in arcs.iter().enumerate() {
                let take = mask & (1 << i) != 0;
                if take {
                    if last.is_some_and(|t| t >= l) {
                        continue 'paths;
                    }
                    last = Some(r);
                    score += logit;
                }
                if take != label {
                    penalty += weight;
                }
            }
            z += score.exp();
            sum += score.exp() * penalty;
        }
        let reference: f64 = arcs.iter().filter(|a| a.2).map(|a| a.4).sum();
        sum / z + alpha * (z.ln() - reference)
    }

    #[test]
    fn competing_paths_match_enumeration_and_finite_differences() {
        let mut arcs = [
            (0, 0, true, 1.3, 0.3),
            (0, 1, false, 1., -0.7),
            (1, 2, false, 2., 0.9),
            (2, 2, true, 1.25, -0.2),
            (3, 4, false, 1., 1.7),
        ];
        for alpha in [0., 0.35, 1.] {
            let (value, grad) = objective(&arcs, alpha).unwrap();
            assert!((value - enumerate(&arcs, alpha)).abs() < 1e-12);
            for (i, g) in grad.iter().enumerate() {
                let x = arcs[i].4;
                arcs[i].4 = x + 1e-6;
                let plus = enumerate(&arcs, alpha);
                arcs[i].4 = x - 1e-6;
                let minus = enumerate(&arcs, alpha);
                arcs[i].4 = x;
                assert!((g - (plus - minus) / 2e-6).abs() < 1e-8);
            }
        }
    }

    #[test]
    fn empty_extreme_and_invalid_graphs() {
        assert_eq!(objective(&[], 1.).unwrap(), (0., vec![]));
        let a = (0, 1, true, 1., -1000.);
        let b = (1, 2, false, 2., 1000.);
        assert_eq!(objective(&[a, b], 1.).unwrap(), (2003., vec![-1., 1.]));
        assert!(objective(&[b, a], 1.).is_err());
        assert!(objective(&[a, a], 1.).is_err());
        assert!(objective(&[a; 193], 1.).is_err());
        assert!(objective(&[(0, 0, false, 1., f64::NAN)], 1.).is_err());
        assert!(objective(&[], -0.1).is_err());
    }
}
