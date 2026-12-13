//! Directional GGX albedo E(mu, roughness) and its cosine-weighted average.
//! Tabulate a unit-Fresnel reflector once, independent of scene illumination.
//! Integrate over GGX half vectors, with the NDF and Jacobian cancelled.
use std::sync::OnceLock;
const N: usize = 64;
const SAMPLES: usize = 2048;
pub(super) const TEXELS: u64 = (N * N) as u64;
fn directional(mu: f64, alpha: f64, half: &[[f64; 2]]) -> f64 {
    if alpha == 0. || mu == 0. {
        return 1.;
    }
    let vx = (1. - mu * mu).sqrt();
    let a2 = alpha * alpha;
    let view = (mu * mu * (1. - a2) + a2).sqrt();
    let mut sum = 0.;
    for &[hx, hz] in half {
        let vh = vx * hx + mu * hz;
        let nl = 2. * vh * hz - mu;
        if nl > 0. {
            let light = (nl * nl * (1. - a2) + a2).sqrt();
            sum += 2. * vh * nl / (hz * (nl * view + mu * light));
        }
    }
    (sum / (half.len() as f64)).clamp(0., 1.)
}
pub(super) fn table() -> &'static [u8] {
    static TABLE: OnceLock<Vec<u8>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut out = Vec::with_capacity(4 * N * N);
        let mut half = vec![[0.; 2]; SAMPLES];
        let unit = |n: usize| n as f64 / (N - 1) as f64;
        for r in 0..N {
            let alpha = unit(r).powi(2);
            for (i, h) in half.iter_mut().enumerate() {
                let u = (i as f64 + 0.5) / SAMPLES as f64;
                let hz = ((1. - u) / (1. - u + alpha * alpha * u)).sqrt();
                let phi =
                    std::f64::consts::TAU * f64::from((i as u32).reverse_bits()) / 4_294_967_296.;
                *h = [(1. - hz * hz).max(0.).sqrt() * phi.cos(), hz];
            }
            let e: [f64; N] = std::array::from_fn(|x| directional(unit(x), alpha, &half));
            let avg = (1..N)
                .map(|i| unit(i) * e[i] + unit(i - 1) * e[i - 1])
                .sum::<f64>()
                / (N - 1) as f64;
            for x in e {
                for value in [x, avg] {
                    out.extend_from_slice(&((value * 65535.).round() as u16).to_le_bytes());
                }
            }
        }
        out
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn perfect_mirror_and_maximum_roughness_agree_with_analytic_integrals() {
        let read =
            |i: usize| f64::from(u16::from_le_bytes([table()[i * 4], table()[i * 4 + 1]])) / 65535.;
        assert_eq!(read(N - 1), 1.);
        // alpha=1, mu=1, unit Fresnel gives integral_0^1 x/(x+1) dx.
        assert!((read(N * N - 1) - (1. - std::f64::consts::LN_2)).abs() < 0.001);
        for i in 0..N * N {
            assert!((0.0..=1.).contains(&read(i)));
        }
    }
}
