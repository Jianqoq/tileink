//! Independent f64 checks of probabilities, including rejected realizations.
//! A unit-reflectance GGX layer at normal incidence has single-scatter
//! albedo 1 - ln(2) at alpha=1. No rendered color is needed to test it.
use super::*;
use glam::DVec3;
use std::f64::consts::PI;
use tileink::scene3d::{
    pbr,
    sampling::{Sampler, Sequence, Sequences},
};
const SIDE: usize = 113;
const fn at(p: usize, k: usize) -> usize {
    (k / 3) * 3 * SIDE * SIDE + ((p / SIDE) * 3 + k % 3) * SIDE + p % SIDE
}
fn near(a: f64, b: f64) {
    assert!(
        (a - b).abs() < 2e-5 + 0.0005 * b.abs(),
        "actual {a} expected {b}"
    );
}
fn transmission_pdf(d: DVec3, eta: f64, alpha: f64) -> f64 {
    // Below this cosine the refractive half vector faces away from the
    // incident ray. Only the broad proposal can generate this direction.
    if d.z <= eta {
        return 0.;
    }
    let v = DVec3::NEG_Z;
    let h = (v * eta + d).normalize();
    let a = h.dot(v).abs();
    let b = h.dot(d).abs();
    let fresnel = f64::midpoint(
        ((eta * a - b) / (eta * a + b)).powi(2),
        ((a - eta * b) / (a + eta * b)).powi(2),
    );
    let ndf = alpha * alpha / (PI * (1. + (alpha * alpha - 1.) * a * a).powi(2));
    ndf * a * (1. - fresnel) * b / (eta * a - b).powi(2)
}
#[test]
fn light_physics_ggx_reciprocity_glass_jacobian_and_conditional_mis() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let quad = Mesh::new(&ctx, &vertices(), &[0, 2, 1, 2, 0, 3])?;
    let chain = LodChain::new(&quad);
    let tex = ctx.create_texture(1, 1)?;
    let scene = layers(&ctx, &chain, &tex, &[0.25])?;
    let mut cache = QueryCache::new(&d);
    let view = scene.queries(&mut cache, |_| QueryFlags::default())?;
    let mut primary = GpuVisibility::new(&d, [SIDE as u32; 2])?;
    let (atlas, job) = pbr::Atlas::upload(&ctx, [])?;
    job.wait()?;
    let mut paths = GpuPathSampler::new(&primary)?;
    let mut lights = GpuLights::new(&d, &[])?;
    let env = GpuEnvironment::from_latlong(&d, [1, 1], &[[1.; 3]])?;
    lights.set_environment(Some(env))?;
    let draw = LightDraw {
        sampler: Sampler::new(2973, Sequences::uniform(Sequence::Pcg), 16)?,
        index: 0,
        mask: 255,
    };
    let budget = PathBudget {
        max_bounces: 0,
        ..Default::default()
    };
    let metal = pbr::Material {
        metallic: 1.,
        roughness: 1.,
        ..Default::default()
    };
    let glass = pbr::Material {
        metallic: 0.,
        roughness: 0.7,
        transmission: 1.,
        thickness: 1.,
        ior: 1.5,
        ..Default::default()
    };
    let anis = pbr::Material {
        anisotropy: 1.,
        roughness: 0.4,
        ..metal.clone()
    };
    let layers = [
        metal,
        glass.clone(),
        anis.clone(),
        pbr::Material {
            rotation: std::f32::consts::FRAC_PI_2,
            ..anis
        },
        pbr::Material {
            iridescence: 1.,
            film_nm: [300.; 2],
            film_ior: 1.35,
            ..glass
        },
        pbr::Material {
            clearcoat: 0.8,
            coat_roughness: 0.33,
            sheen: [1.; 3],
            sheen_roughness: 0.6,
            ..Default::default()
        },
    ];
    let mut reflection = [0usize; 6];
    for (j, m) in layers.iter().enumerate() {
        primary.set_materials(&atlas, std::slice::from_ref(m))?;
        primary.run(view, PrimaryCamera::default())?.wait()?;
        paths.run(view, &primary, &lights, draw, budget)?.wait()?;
        let out = d.read_f32(paths.output().unwrap())?;
        assert!(out.iter().flatten().all(|x| x.is_finite()));
        let mut valid = 0;
        let mut energy = 0.;
        let mut axes = 0.;
        for p in 0..SIDE * SIDE {
            let t = |i| out[at(p, i)].map(f64::from);
            let [a, b, w, _] = t(7);
            near(a, 1. / (4. * PI));
            near(w, a * a / (a * a + b * b));
            if t(0)[3] == f64::from(PathStop::Null as u32) {
                continue;
            }
            let [x, y, z, pdf] = t(1);
            assert!(pdf > 0.);
            valid += 1;
            axes += x * x - y * y;
            if z < 0. {
                reflection[j] += 1;
            }
            let [f, g, w, _] = t(8);
            near(f, pdf);
            near(g, 1. / (4. * PI));
            near(w, f * f / (f * f + g * g));
            let reverse = t(11)[3];
            match j {
                0 => {
                    near(pdf, 1. / (4. * PI));
                    near(reverse * (1. - z), 2. * pdf);
                    energy += reverse * (-z) / pdf;
                }
                1 if z > 0. => {
                    // The diagnostic walk has no transport LUT. Its rough-solid
                    // proposal mixes the Jacobian with cosine draws on both sides.
                    let broad = 0.49 * 0.61;
                    let single = transmission_pdf(DVec3::new(x, y, z), 1. / 1.5, 0.49);
                    near(pdf, (1. - broad) * single + broad * z / (2. * PI));
                }
                2 | 3 => {
                    let h = (DVec3::new(x, y, z) - DVec3::Z).normalize();
                    let long = if j == 2 { h.y } else { h.x };
                    near(
                        pdf,
                        1. / (4.
                            * PI
                            * 0.16
                            * (1. + (1. / 0.16_f64.powi(2) - 1.) * long * long).powi(2)),
                    );
                }
                _ => {}
            }
        }
        let n = (SIDE * SIDE) as f64;
        println!(
            "layer {j} valid {valid} reflected {} energy {} axis {}",
            reflection[j],
            energy / n,
            axes / n
        );
        assert!(valid > 500);
        if j == 0 {
            assert!((f64::from(valid) / n - 0.5).abs() < 0.015);
            assert!((energy / n - (1. - 2_f64.ln())).abs() < 0.015);
        }
        if j == 2 {
            assert!(axes / n > 0.12);
        }
        if j == 3 {
            assert!(axes / n < -0.12);
        }
    }
    assert!(reflection[1].abs_diff(reflection[4]) > 30);
    Ok(())
}
