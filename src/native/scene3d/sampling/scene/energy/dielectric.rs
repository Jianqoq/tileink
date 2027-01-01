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

// The two directions of an air/glass interface share material roughness.
// Preinterpolate the fixed axes of the existing LUT, in the same order as
// its shader interpolation, leaving the cosine axis for the hit shader.
// Moving the cosine interpolation last changes only floating-point rounding.
pub(in crate::native::scene3d::sampling::scene) fn glass_profile(
    roughness: f32,
    ior: f32,
) -> [[u32; 4]; 2 * SIDE] {
    let alpha = roughness.clamp(0., 1.).powi(2).max(0.001);
    let split = |coordinate: f32| {
        let p = coordinate.clamp(0., 1.) * (SIDE - 1) as f32;
        let cell = (p as usize).min(SIDE - 2);
        (cell, p - cell as f32)
    };
    let (y, fy) = split((alpha * alpha).sqrt().sqrt());
    let table = glass();
    let lerp = |a: f32, b: f32, f: f32| a + (b - a) * f;
    let mut profile = [[0; 4]; 2 * SIDE];
    for (rows, eta) in profile
        .as_chunks_mut::<SIDE>()
        .0
        .iter_mut()
        .zip([ior.recip(), ior])
    {
        let (z, fz) = split(0.5 * eta.log2().abs());
        for (x, row) in rows.iter_mut().enumerate() {
            *row = std::array::from_fn(|c| {
                let plane = |z: usize| {
                    let k = x + SIDE * (y + SIDE * z);
                    lerp(
                        f32::from_bits(table[k][c]),
                        f32::from_bits(table[k + SIDE][c]),
                        fy,
                    )
                };
                lerp(plane(z), plane(z + 1), fz).to_bits()
            });
        }
    }
    profile
}

#[test]
fn glass_profile_matches_trilinear_lookup() {
    let table = glass();
    let grid = |v: f64| {
        let p = v.clamp(0., 1.) * 12.;
        let i = (p as usize).min(11);
        (i, p - i as f64)
    };
    let lerp = |a: f64, b: f64, f: f64| a + (b - a) * f;
    for roughness in [0.001_f32, 0.2, 0.47, 0.91, 1.] {
        let (j, fy) = grid(f64::from(roughness).max(0.001_f64.sqrt()));
        for ior in [1.01_f32, 1.33, 1.5, 2.4, 5.] {
            let profile = glass_profile(roughness, ior);
            for (side, eta) in [ior.recip(), ior].into_iter().enumerate() {
                let (k, fz) = grid(0.5 * f64::from(eta).log2().abs());
                for t in 0..=256 {
                    let (i, fx) = grid(f64::from(t) / 256.);
                    for c in 0..4 {
                        let edge = |y: usize, z: usize| {
                            let a = i + SIDE * (y + SIDE * z);
                            lerp(
                                f64::from(f32::from_bits(table[a][c])),
                                f64::from(f32::from_bits(table[a + 1][c])),
                                fx,
                            )
                        };
                        let plane = |z| lerp(edge(j, z), edge(j + 1, z), fy);
                        let expected = lerp(plane(k), plane(k + 1), fz);
                        let a = i + side * SIDE;
                        let actual = lerp(
                            f64::from(f32::from_bits(profile[a][c])),
                            f64::from(f32::from_bits(profile[a + 1][c])),
                            fx,
                        );
                        assert!(
                            (actual - expected).abs() < 1e-6,
                            "{roughness} {eta} {t} {c}"
                        );
                    }
                }
            }
        }
    }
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
