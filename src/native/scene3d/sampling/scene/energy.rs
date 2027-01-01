//! Material-only quadrature, independent of a camera, scene or frame.
//! Each texel stores the Smith-GGX directional albedo for a white reflector,
//! the same integral with dielectric Fresnel (IOR 1.5), and the cosine
//! average of the first channel. Match the separable G2 in response.hlsli.
use glam::DVec3;
use std::collections::BTreeMap;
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

/// Directional curves for a palette with constant roughness and isotropic GGX.
/// Slots shared by materials with equal roughness keep the table no larger
/// than the general two-dimensional table.
pub(super) struct AlbedoProfiles {
    pub values: Vec<[u32; 4]>,
    pub offsets: Vec<u32>,
}

impl AlbedoProfiles {
    pub(super) fn new(constants: &[[u32; 4]]) -> Option<Self> {
        let (materials, _) = constants.as_chunks::<12>();
        let mut by_roughness = BTreeMap::new();
        let mut offsets = Vec::with_capacity(materials.len());
        let mut values = Vec::new();
        for material in materials {
            let mut roughness = f32::from_bits(material[1][1]);
            let flags = f32::from_bits(material[1][3]) as u32;
            // Match the identity-texture specular/glossiness decode.
            if flags & 8 != 0 {
                roughness = 1. - (1. - roughness);
            }
            if !roughness.is_finite() {
                return None;
            }
            roughness = roughness.clamp(0., 1.);
            let alpha = if roughness > 0. {
                (roughness * roughness).max(0.001)
            } else {
                0.
            };
            let coordinate = (alpha * alpha).sqrt().sqrt() * (SIDE - 1) as f32;
            let next = values.len() as u32;
            let offset = *by_roughness.entry(coordinate.to_bits()).or_insert(next);
            offsets.push(offset);
            if offset != next {
                continue;
            }
            if by_roughness.len() > SIDE {
                return None;
            }
            let y = (coordinate as usize).min(SIDE - 2);
            let f = coordinate - y as f32;
            let source = table();
            for x in 0..SIDE {
                values.push(std::array::from_fn(|channel| {
                    let a = f32::from_bits(source[x + y * SIDE][channel]);
                    let b = f32::from_bits(source[x + (y + 1) * SIDE][channel]);
                    (a + (b - a) * f).to_bits()
                }));
            }
        }
        Some(Self { values, offsets })
    }
}

mod dielectric;

pub(super) use dielectric::{glass, glass_profile};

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

#[test]
fn albedo_profiles_share_roughness_and_match_bilinear_lookup() {
    let material = |roughness: f32, flags: f32| {
        let mut factors = [[0; 4]; 12];
        factors[1][1] = roughness.to_bits();
        factors[1][3] = flags.to_bits();
        factors
    };
    let roughness = [0.22, 0.8, 0.8, 1., 0., 0.001];
    let constants = roughness
        .into_iter()
        .enumerate()
        .flat_map(|(i, r)| material(r, if i == 0 { 8. } else { 0. }))
        .collect::<Vec<_>>();
    let profiles = AlbedoProfiles::new(&constants).unwrap();
    assert_eq!(profiles.offsets[1], profiles.offsets[2]);
    assert_eq!(profiles.values.len(), SIDE * (roughness.len() - 1));
    let source = table();
    let lerp = |a: f64, b: f64, f: f64| a + (b - a) * f;
    for (m, r) in roughness.into_iter().enumerate() {
        let r = if m == 0 { 1. - (1. - r) } else { r };
        let y = 32.
            * if r == 0. {
                0.
            } else {
                f64::from(r).max(0.001_f64.sqrt())
            };
        let j = (y as usize).min(31);
        let fy = y - j as f64;
        for angle in 0..=128 {
            let x = f64::from(angle) * 0.25;
            let i = (x as usize).min(31);
            let fx = x - i as f64;
            let k = profiles.offsets[m] as usize + i;
            for c in 0..3 {
                let edge = |data: &[[u32; 4]], a: usize| {
                    lerp(
                        f64::from(f32::from_bits(data[a][c])),
                        f64::from(f32::from_bits(data[a + 1][c])),
                        fx,
                    )
                };
                let expected = lerp(
                    edge(source, i + j * SIDE),
                    edge(source, i + (j + 1) * SIDE),
                    fy,
                );
                assert!((edge(&profiles.values, k) - expected).abs() < 1e-6);
            }
        }
    }
    let many = (0..=SIDE)
        .flat_map(|i| material(i as f32 / SIDE as f32, 0.))
        .collect::<Vec<_>>();
    assert!(AlbedoProfiles::new(&many).is_none());
}
