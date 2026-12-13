use super::{
    device::{DemoResult, context},
    geometry::sphere,
    metrics::{Metrics, SAMPLES, WARMUP, compare_coverage},
};
use std::time::Instant;
use tileink::{scene3d::*, *};

const SIZE: [u32; 2] = [1280, 720];

pub(super) fn view(offset: f32) -> View {
    View {
        camera: Mat4::from_rotation_x(0.47) * Mat4::from_translation(Vec3::new(offset, -4., -3.)),
        light: Vec3::new(-0.3, 0.9, 0.5),
        ..View::default()
    }
}

pub fn run() -> DemoResult {
    let mut args = std::env::args().skip(1);
    let option = args.next();
    let timing = option.as_deref() == Some("--gpu");
    let cycles = match option.as_deref() {
        None | Some("--gpu") => None,
        Some("--stress") => Some(
            args.next()
                .ok_or("missing stress cycles")?
                .parse::<std::num::NonZeroUsize>()?
                .get(),
        ),
        Some(_) => return Err("expected --gpu or --stress N".into()),
    };
    if args.next().is_some() {
        return Err("unexpected argument".into());
    }
    let mut ctx = context()?;
    ctx.set_gpu_timing(timing)?;
    let white = ctx.create_texture(1, 1)?;
    white.upload_rgba8(vec![255; 4])?.wait()?;
    let high = sphere(&ctx, 96)?;
    let lower = [sphere(&ctx, 48)?, sphere(&ctx, 32)?, sphere(&ctx, 24)?];
    let mut lod = LodChain::new(&high);
    for (&segments, mesh) in [48., 32., 24.].iter().zip(&lower) {
        // On the unit sphere each second partial of the parameterization
        // has length <= 1. Linear interpolation on a grid triangle deviates
        // by at most half the squared step. Include the reference mesh too.
        let bound = |n: f32| 0.5 * (std::f32::consts::TAU / n).powi(2);
        lod.push(mesh, bound(segments) + bound(96.))?;
    }
    let mut objects = Vec::new();
    let mut scene = Scene3D::new(&ctx);
    for row in 0..16 {
        for col in -16..=16 {
            let position = Vec3::new(col as f32, 0., -(row as f32));
            let model = Mat4::from_translation(position) * Mat4::from_scale(Vec3::splat(0.38));
            let material = Material {
                base_color: [0.14 + row as f32 * 0.04, 0.67, 0.86 - col as f32 * 0.008],
                metallic: 0.3,
                roughness: 0.4,
                ..Material::new(&white)
            };
            scene.set(
                objects.len() as u64,
                SceneInstance {
                    geometry: &lod,
                    model,
                    material,
                },
            )?;
            objects.push(LitInstance {
                motion_id: objects.len() as u64,
                mesh: &high,
                model,
                material,
            });
        }
    }
    let light = Lighting {
        samples: 4,
        environment_scale: 0.15,
        ..Lighting::new(&white)
    };
    if let Some(n) = cycles {
        return super::stress::run(&ctx, &scene, light, n);
    }
    measure(&ctx, &objects, &scene, light, timing)
}

fn measure(
    ctx: &NativeContext,
    objects: &[LitInstance<'_>],
    scene: &Scene3D<'_>,
    light: Lighting<'_>,
    timing: bool,
) -> DemoResult {
    let target = ctx.create_texture(SIZE[0], SIZE[1])?;
    let mut renderers = [Renderer3D::new(ctx), Renderer3D::new(ctx)];
    let mut metrics = [Metrics::default(), Metrics::default()];
    let mut stats = SceneStats::default();
    let selected = ctx.create_texture(SIZE[0], SIZE[1])?;
    let settings = RenderSettings {
        max_error_pixels: 1.,
        ..Default::default()
    };
    for frame in 0..WARMUP + SAMPLES {
        let offset = (frame as f32 * 0.11).sin() * 1.2;
        let view = view(offset);
        for i in [frame % 2, 1 - frame % 2] {
            let start = Instant::now();
            let receipts = if i == 0 {
                renderers[i].render_lit(&target, SIZE, view, objects, light)?
            } else {
                let frame =
                    scene.render(&mut renderers[i], &selected, SIZE, view, light, settings)?;
                stats = frame.stats;
                frame.submissions
            };
            metrics[i].record(ctx, frame, start, receipts, timing)?;
        }
    }
    let reference = target.readback()?.readback()?;
    let image = selected.readback()?.readback()?;
    reference.save("target/scale-full.png")?;
    image.save("target/scale-lod.png")?;
    let changed = compare_coverage(&reference, &image)?;
    let [full, lod] = metrics;
    println!(
        "{}",
        serde_json::json!({
            "backend": format!("{:?}", ctx.backend()), "objects": objects.len(),
            "size": SIZE, "warmup": WARMUP, "samples": SAMPLES, "timestamps": timing,
            "full": full.report()?, "lod": lod.report()?,
            "last_frame": {
                "coverage_changed_within_one_pixel": changed,
                "culled": stats.culled, "simplified": stats.simplified,
                "triangles": stats.triangles, "surface_bytes": stats.surface_bytes,
            }
        })
    );
    Ok(())
}
