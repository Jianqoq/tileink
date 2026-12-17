//! Material-only quadrature, independent of a camera, scene or frame.
//! Each texel stores the Smith-GGX directional albedo for a white reflector,
//! the same integral with dielectric Fresnel (IOR 1.5), and the cosine
//! average of the first channel. Match the separable G2 in response.hlsli.
use glam::DVec3;
use std::sync::OnceLock;

const SIDE: usize = 33;
fn visible<const N: usize>(mu: f64, a: f64, mut sample: impl FnMut(f64, f64)) {
    let v = DVec3::new((1. - mu * mu).sqrt(), 0., mu);
    let scale = DVec3::new(a, a, 1.);
    let n = (v * scale).normalize();
    let t = DVec3::Y;
    let b = n.cross(t);
    // Integrating on the visible-normal disk resolves even very narrow lobes.
    for i in 0..N {
        let r = ((i as f64 + 0.5) / N as f64).sqrt();
        let (s, c) = (2.399_963_229_728_653 * i as f64).sin_cos();
        let x = r * c;
        let y = (1. - x * x).sqrt() * (1. - n.z) * 0.5 + r * s * (1. + n.z) * 0.5;
        let h = ((t * x + b * y + n * (1. - x * x - y * y).max(0.).sqrt()) * scale).normalize();
        let vh = v.dot(h).clamp(0., 1.);
        sample(vh, h.z);
    }
}
fn integrate(mu: f64, a: f64) -> [f64; 2] {
    let mut e = [0.; 2];
    const N: usize = 4096;
    visible::<N>(mu, a, |vh, hz| {
        let z = 2. * vh * hz - mu;
        if z <= 0. {
            return;
        }
        let g = 2. * z / (z + (a * a + (1. - a * a) * z * z).sqrt());
        let k = (1.25 + vh * vh).sqrt();
        let f = f64::midpoint(
            ((vh - k) / (vh + k)).powi(2),
            ((2.25 * vh - k) / (2.25 * vh + k)).powi(2),
        );
        e[0] += g;
        e[1] += g * f;
    });
    e.map(|x| x / N as f64)
}

pub(super) fn table() -> &'static [[u32; 4]] {
    static TABLE: OnceLock<Vec<[u32; 4]>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut data = Vec::with_capacity(SIDE * SIDE);
        let step = 1. / (SIDE - 1) as f64;
        for y in 0..SIDE {
            let a = (y as f64 * step).powi(2);
            let row: [_; SIDE] = std::array::from_fn(|i| integrate((i as f64 * step).max(1e-6), a));
            let average = row
                .iter()
                .enumerate()
                .map(|(i, v)| v[0] * i as f64 * step * step * if i + 1 == SIDE { 1. } else { 2. })
                .sum::<f64>() as f32;
            data.extend(row.map(|[e, f]| [e as f32, f as f32, average, 0.].map(f32::to_bits)));
        }
        data
    })
}

mod dielectric;

pub(super) use dielectric::glass;

#[test]
fn smith_limits() {
    let lut = table();
    assert_eq!(f32::from_bits(lut[SIDE - 1][0]), 1.);
    let rough = lut[SIDE * SIDE - 1].map(f32::from_bits);
    assert!((rough[0] - (1. - std::f32::consts::LN_2)).abs() < 0.0001);
    assert!(
        lut.iter()
            .flatten()
            .all(|&x| (0.0..=1.).contains(&f32::from_bits(x)))
    );
}
