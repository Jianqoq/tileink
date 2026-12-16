//! Independent numerical oracle. No renderer imports or shader helpers.
//! All sums are in a common measure. Integrate finite distributions by
//! enumeration, including paths that only one receiver can see.
pub fn integral(terms: impl IntoIterator<Item = f64>) -> f64 {
    let (mut sum, mut error) = (0.0_f64, 0.0);
    for term in terms {
        let next = sum + term;
        error += if term.abs() > sum.abs() {
            (term - next) + sum
        } else {
            (sum - next) + term
        };
        sum = next;
    }
    sum + error
}

pub fn probabilities(weights: &[f64]) -> Vec<f64> {
    let sum = integral(weights.iter().copied());
    assert!(sum > 0. && sum.is_finite() && weights.iter().all(|x| *x >= 0.));
    weights.iter().map(|x| x / sum).collect()
}

/// An independent sum in log space avoids the f32 implementation's scaling.
pub fn partition(samples: &[(f64, f64)], power: f64) -> Vec<f64> {
    let logs: Vec<_> = samples
        .iter()
        .map(|&(count, pdf)| power * (count.ln() + pdf.ln()))
        .collect();
    let max = logs.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    probabilities(&logs.iter().map(|l| (l - max).exp()).collect::<Vec<_>>())
}

/// A differential patch subtends cos(theta)/r^2 steradians. Compute the
/// ratio from two world-space offsets and a common patch normal.
pub fn jacobian(offsets: [[f64; 3]; 2], normal: [f64; 3], pdf: [[f64; 2]; 2]) -> f64 {
    let projected = |i: usize| {
        let d = offsets[i];
        let dot = |a: [f64; 3]| integral((0..3).map(|k| d[k] * a[k]));
        dot(normal).abs() * dot(d).powf(-1.5) * pdf[i][0] * pdf[i][1]
    };
    projected(1) / projected(0)
}

/// Enumerate the distribution over the selected key, without RNG or
/// incremental replacement. Return probabilities and the expected RGB.
pub fn ris(rgb: &[[f64; 3]], q: &[f64], target: &[f64], draws: usize) -> (Vec<f64>, [f64; 3]) {
    let n = q.len();
    let mut selection = vec![0.; n];
    let mut mean = [0.; 3];
    assert!((1..=6).contains(&draws) && n <= 8);
    for mut word in 0..n.pow(draws as u32) {
        let mut multiplicity = vec![0.; n];
        let mut chance = 1.;
        for _ in 0..draws {
            let i = word % n;
            word /= n;
            chance *= q[i];
            multiplicity[i] += 1.;
        }
        let masses: Vec<_> = (0..n).map(|i| multiplicity[i] * target[i] / q[i]).collect();
        let sum = integral(masses.iter().copied());
        if sum == 0. {
            continue;
        }
        for i in 0..n {
            if masses[i] == 0. {
                continue;
            }
            let p = chance * masses[i] / sum;
            selection[i] += p;
            for (c, v) in mean.iter_mut().enumerate() {
                *v += p * rgb[i][c] * sum / (draws as f64 * target[i]);
            }
        }
    }
    (selection, mean)
}

/// Unrelated to the renderer's PCG, Sobol, blue-noise and Z++ sequences.
pub struct Independent(pub u64);
impl Independent {
    pub fn draw(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((z ^ (z >> 31)) >> 11) as f64 / 9_007_199_254_740_992.
    }
}
#[derive(Default)]
pub struct Moments {
    n: u64,
    pub mean: f64,
    m2: f64,
}
impl Moments {
    pub fn push(&mut self, x: f64) {
        assert!(x.is_finite());
        self.n += 1;
        let delta = x - self.mean;
        self.mean += delta / self.n as f64;
        self.m2 += delta * (x - self.mean);
    }
    pub fn check(&self, expected: f64) {
        let n = self.n as f64;
        let se = (self.m2 / (n * (n - 1.))).sqrt();
        assert!(
            (expected - self.mean).abs() <= 6. * se + 2e-6 * expected.abs().max(1.),
            "expected {expected} observed {} SE {se}",
            self.mean
        );
    }
}
