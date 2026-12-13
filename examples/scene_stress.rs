//! Deterministic, shadowed PBR workload. Times include all frame submissions.
//! Run with: `--example scene_stress -- [instances] [base|layered|crowd] [poses]`
#[cfg(tileink_native_runtime)]
#[path = "scene_stress/crowd.rs"]
mod crowd;
#[cfg(tileink_native_runtime)]
#[path = "../tests/support/graphics.rs"]
mod graphics;
#[cfg(tileink_native_runtime)]
use tileink::{scene3d::*, *};

#[cfg(not(tileink_native_runtime))]
fn main() {}

#[cfg(tileink_native_runtime)]
type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

#[cfg(tileink_native_runtime)]
fn main() -> TestResult {
    use std::time::Instant;
    let count = std::env::args()
        .nth(1)
        .map(|s| s.parse::<usize>())
        .transpose()?
        .unwrap_or(100_000);
    if !(1..=100_000).contains(&count) {
        return Err("expected 1..=100000 instances".into());
    }
    let mode = std::env::args().nth(2).unwrap_or_else(|| "base".into());
    let (layered, animated) = match mode.as_str() {
        "base" => (false, false),
        "layered" => (true, false),
        "crowd" => (true, true),
        _ => return Err("expected base, layered or crowd".into()),
    };
    let phases = std::env::args()
        .nth(3)
        .map(|v| v.parse::<usize>())
        .transpose()?
        .unwrap_or(64);
    if !(1..=256).contains(&phases) {
        return Err("expected 1..=256 independent poses".into());
    }
    let phases = phases.min(count);
    let mut ctx = graphics::context()?;
    ctx.set_gpu_timing(true)?;
    let baseline = ctx.memory_usage();
    let env = white(&ctx)?;
    let color = [120, 180, 240, 255, 224, 128, 100, 255].repeat(2048);
    let normal = [120, 136, 255, 255, 139, 120, 242, 255].repeat(2048);
    let maps = if layered {
        vec![([64, 64], color.as_slice()), ([64, 64], normal.as_slice())]
    } else {
        Vec::new()
    };
    let (atlas, upload) = pbr::Atlas::upload(&ctx, maps)?;
    upload.wait()?;
    let vertices = [[-0.3, -0.3], [0.3, -0.3], [0., 0.3]].map(|[x, y]| Vertex {
        position: [x, y, 0.],
        normal: [0., 0., 1.],
        uv: [x + 0.5, y + 0.5],
    });
    let mesh = Mesh::with_attributes(
        &ctx,
        &vertices,
        &[0, 1, 2],
        &[pbr::Attributes::default(); 3],
    )?;

    let crowd = animated
        .then(|| crowd::Crowd::new(&ctx, phases))
        .transpose()?;
    let geometry = if let Some(c) = &crowd {
        c.phases
            .iter()
            .map(|s| LodChain::new(&c.mesh).with_stream(s, None))
            .collect::<Result<Vec<_>, _>>()?
    } else {
        vec![LodChain::new(&mesh)]
    };
    let materials = if layered {
        crowd::materials()
    } else {
        vec![pbr::Material::default()]
    };
    let mut lighting = Lighting::new(&env);
    lighting.shadow = Some(ShadowMap {
        center: Vec3::ZERO,
        radius: 4.5,
        bias: 0.001,
    });
    let size = [1280, 720];
    let dst = ctx.create_texture(size[0], size[1])?;
    let mut renderer = Renderer3D::new(&ctx);
    let width = (count as f32).sqrt().ceil();
    let spacing = 6.0 / width;
    let list = (0..count)
        .map(|i| {
            let offset = Vec3::new((i % width as usize) as f32, (i / width as usize) as f32, 0.)
                * spacing
                - Vec3::new(3., 3., 0.);
            pbr::Instance {
                motion_id: i as u64 + 1,
                geometry: &geometry[phase_for(i, count, geometry.len())],
                model: Mat4::from_translation(offset) * Mat4::from_scale(Vec3::splat(spacing)),
                material: i % materials.len(),
            }
        })
        .collect::<Vec<_>>();
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &materials,
        instances: &list,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        contact_radius: 0.,
        max_transparent_layers: 1,
    };
    let mut cpu = Vec::new();
    let mut gpu = Vec::new();
    let mut elapsed = Vec::new();
    let mut peak = None;
    let mut animation = Vec::new();
    for i in 0..19 {
        let start = Instant::now();
        let poses = if let Some(c) = &crowd {
            c.animate(i)?
        } else {
            Vec::new()
        };
        let frame = scene.render(&mut renderer, &dst, size, View::default(), lighting)?;
        let record = start.elapsed();
        if i == 3 {
            peak = ctx.memory_usage();
        }
        let mut device = std::time::Duration::ZERO;
        for pass in poses {
            device += pass.wait_with_gpu_time()?.ok_or("no GPU timestamps")?;
        }
        if i >= 4 {
            animation.push(device);
        }
        for pass in frame.submissions {
            device += pass.wait_with_gpu_time()?.ok_or("no GPU timestamps")?;
        }
        if i >= 4 {
            elapsed.push(start.elapsed());
            cpu.push(record);
            gpu.push(device);
        }
        if i == 18 {
            let delta = baseline
                .zip(peak)
                .map(|(a, b)| b.used_bytes.saturating_sub(a.used_bytes) / 1_048_576);
            println!(
                "mode={mode} instances={count} phases={} indirect={} submitted={} inflight_delta_MiB={delta:?}",
                crowd.as_ref().map_or(0, |c| c.phases.len()),
                frame.stats.gpu_visibility,
                frame.stats.triangles
            );
        }
    }
    for (name, mut samples) in [
        ("submit", cpu),
        ("gpu", gpu),
        ("animation", animation),
        ("wall", elapsed),
    ] {
        samples.sort();
        println!(
            "{name}_ms median={:.3} max={:.3}",
            samples[7].as_secs_f64() * 1000.,
            samples[14].as_secs_f64() * 1000.
        );
    }
    ctx.check_validation()?;
    Ok(())
}
#[cfg(tileink_native_runtime)]
fn white(ctx: &NativeContext) -> TestResult<NativeTexture> {
    let t = ctx.create_texture(1, 1)?;
    let mut ui = NativeRenderer::with_context(ctx, 1, 1)?;
    ui.set_clear_color(peniko::Color::WHITE);
    ui.render_to_texture(&Canvas::new(1, 1, 1.), &t)?.wait()?;
    Ok(t)
}

// Contiguous ranges preserve instancing and keep pose diversity independent of material index.
#[cfg(tileink_native_runtime)]
const fn phase_for(i: usize, count: usize, phases: usize) -> usize {
    i * phases / count
}

#[cfg(all(tileink_native_runtime, test))]
#[test]
fn every_pose_is_used_and_loads_differ_by_at_most_one() {
    for (n, k) in [(1, 1), (7, 7), (10000, 64), (100000, 256)] {
        let mut counts = vec![0; k];
        for i in 0..n {
            counts[phase_for(i, n, k)] += 1;
        }
        assert!(
            counts
                .iter()
                .all(|&c| c >= 1 && (n / k..=n.div_ceil(k)).contains(&c))
        );
    }
}
