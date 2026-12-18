//! Missing single-scatter flux of a solid dielectric, tabulated in both
//! directions. The compensation lobe in response.hlsli uses radiance units,
//! so integrate *flux* here, before any refractive eta-squared conversion.
use std::sync::OnceLock;
const SIDE: usize = 13;
fn loss(mu: f64, a: f64, ratio: f64) -> f64 {
    if a == 0. || ratio == 1. {
        return 0.;
    }
    const N: usize = 1024;
    let g = |z: f64| {
        if z <= 0. {
            0.
        } else {
            2. * z / (z + (z * z + (1. - z * z) * a * a).max(0.).sqrt())
        }
    };
    let mut energy = 0.;
    super::visible::<N>(mu, a, |v, h| {
        let z = 1. - ratio * ratio * (1. - v * v);
        let r = g(2. * v * h - mu);
        if z <= 0. {
            energy += r;
            return;
        }
        let t = z.sqrt();
        let f = f64::midpoint(
            ((ratio * v - t) / (ratio * v + t)).powi(2),
            ((v - ratio * t) / (v + ratio * t)).powi(2),
        );
        energy += f * r + (1. - f) * g(ratio * mu + (t - ratio * v) * h);
    });
    (1. - energy / N as f64).clamp(0., 1.)
}
pub(in crate::native::scene3d::sampling::scene) fn glass() -> &'static [[u32; 4]] {
    static LUT: OnceLock<Vec<[u32; 4]>> = OnceLock::new();
    LUT.get_or_init(|| {
        let mut result = Vec::with_capacity(SIDE.pow(3));
        let step = 1. / (SIDE - 1) as f64;
        for k in 0..SIDE {
            let eta = (2. * step * k as f64).exp2();
            for y in 0..SIDE {
                let alpha = (step * y as f64).powi(2);
                let mut mean = [0.; 2];
                let mut row = [[0.; 2]; SIDE];
                for (i, p) in row.iter_mut().enumerate() {
                    let mu = (step * i as f64).max(1e-6);
                    *p = [eta.recip(), eta].map(|r| loss(mu, alpha, r));
                }
                // The shader interpolates directional loss before multiplying
                // by cosine. Integrate 2 * mu * lerp(Li, Li+1, t) on each
                // interval exactly. Sampling only at the knots would give
                // the grazing knot zero weight, even for a sharp glass lobe.
                for (i, pair) in row.windows(2).enumerate() {
                    let k = 3. * i as f64;
                    for (c, total) in mean.iter_mut().enumerate() {
                        *total +=
                            ((k + 1.) * pair[0][c] + (k + 2.) * pair[1][c]) * step * step / 3.;
                    }
                }
                result.extend(
                    row.map(|[a, b]| [a, b, mean[0], mean[1]].map(|x| (x as f32).to_bits())),
                );
            }
        }
        result
    })
}

#[test]
fn dielectric_furnace() {
    assert_eq!(loss(0.2, 0.9, 1.), 0.);
    assert_eq!(loss(0.1, 0., 1.5), 0.);
    assert!(loss(0.5, 1., 1.5) > 0.3);
    for (k, slice) in glass().as_chunks::<{ SIDE * SIDE }>().0.iter().enumerate() {
        for row in slice.as_chunks::<SIDE>().0 {
            for c in 0..2 {
                let eta = 2f64.powf(k as f64 / 6.).powi(if c == 0 { -1 } else { 1 });
                let v = row[6].map(|x| f64::from(f32::from_bits(x)));
                let norm = v[2 + c] + v[3 - c] / eta.powi(2);
                if norm == 0. {
                    assert_eq!(v[c], 0.);
                    continue;
                }
                // Integrate the interpolated shader response independently.
                // Two Gauss points are exact for cosine times a linear segment.
                let mut recovered = 0.;
                let step = 1. / (SIDE - 1) as f64;
                for (i, pair) in row.windows(2).enumerate() {
                    let [a, b] =
                        [pair[0], pair[1]].map(|x| x.map(|y| f64::from(f32::from_bits(y))));
                    for t in [0.5 - 0.5 / 3f64.sqrt(), 0.5 + 0.5 / 3f64.sqrt()] {
                        let mu = (i as f64 + t) * step;
                        let lerp = |j: usize| a[j] + t * (b[j] - a[j]);
                        let weight = lerp(c) + lerp(1 - c) / eta.powi(2);
                        recovered += v[c] * weight * mu * step / norm;
                    }
                }
                assert!(
                    (recovered - v[c]).abs() < 1e-6,
                    "expected {}, integrated {recovered} at eta {eta}",
                    v[c]
                );
            }
        }
    }
}
