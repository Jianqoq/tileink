//! Compare two consumers issuing primary rays separately vs sharing the same
//! visibility pass. Indirect / path / enhanced also exercise multi-edge
//! history with a moving camera. Readback occurs only after timing.
#[cfg(tileink_native_runtime)]
#[path = "../tests/support/graphics.rs"]
mod graphics;
#[cfg(tileink_native_runtime)]
#[path = "query_support/timing.rs"]
mod timing;
#[cfg(not(tileink_native_runtime))]
fn main() {}
#[cfg(tileink_native_runtime)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use std::time::Instant;
    use tileink::scene3d::{
        sampling::{
            SamplingDevice,
            restir::{Settings, Strategy},
            scene::*,
        },
        *,
    };
    let mode = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "shared".to_owned());
    let (strategy, segments) = match mode.as_str() {
        "separate" | "shared" | "detail" | "stream" | "fresh" | "adaptive" | "quad" => (Strategy::Direct, 1),
        "indirect" => (Strategy::Indirect, 2),
        "path" => (Strategy::Path, 3),
        "enhanced" | "compact" => (Strategy::Enhanced, 4),
        _ => return Err("expected separate, shared, detail, stream, fresh, adaptive, quad, indirect, path, enhanced or compact".into()),
    };
    let w = std::env::args()
        .nth(2)
        .map_or(Ok(1920), |s| s.parse::<u32>())?;
    if !(16..=4096).contains(&w) {
        return Err("invalid width".into());
    }
    let draws = std::env::args()
        .nth(3)
        .map_or(Ok(2), |s| s.parse::<u32>())?;
    // Optional RIS candidate count for the replay throughput benchmark.
    let candidates = std::env::args()
        .nth(4)
        .map_or(Ok(1), |s| s.parse::<u32>())?;
    let size = [w, w * 9 / 16];
    let mut ctx = graphics::context()?;
    ctx.set_gpu_timing(true)?;
    let start_bytes = ctx.memory_usage();
    let d = SamplingDevice::new(&ctx);
    let vertices =
        [[-4., -4., 0.], [4., -4., 0.], [4., 4., 0.], [-4., 4., 0.]].map(|position| Vertex {
            position,
            normal: [0., 0., 1.],
            uv: [0.; 2],
        });
    let mesh = Mesh::new(&ctx, &vertices, &[0, 1, 2, 2, 3, 0])?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let mut source = Scene3D::new(&ctx);
    for (id, z) in [(0, 0.5), (1, -2.)] {
        source.set(
            id,
            SceneInstance {
                geometry: &chain,
                albedo: &tex,
                model: Mat4::from_translation(Vec3::Z * z),
                tint: [1.; 4],
            },
        )?;
    }
    let mut cache = QueryCache::new(&d);
    let mut live = QueryCache::new(&d);
    let flags = |id| QueryFlags {
        endpoints: id == 1 || segments > 1,
        mask: 1,
    };
    let view = source.queries(&mut cache, flags)?;
    let rows = d.upload(
        [2, 3],
        &[
            [1., 0., 0., 0.],
            [1., 0., 0., 0.],
            [0., 1., 0., 0.],
            [0., 1., 0., 0.],
            [0., 0., 1., 0.5],
            [0., 0., 1., -2.],
        ],
    )?;
    let (atlas, up) = pbr::Atlas::upload(&ctx, [])?;
    up.wait()?;
    let mut pass = GpuVisibility::new(&d, size)?;
    pass.enable_motion();
    pass.set_packed_surfaces(true)?;
    pass.request_materials(
        &atlas,
        &[pbr::Material::default()],
        MaterialOutput::Core,
        None,
    )?;
    let mut settings = Settings::new(strategy);
    settings.compact_replay = mode == "compact";
    if mode == "fresh" {
        settings.history_limit = 0;
    }
    let (mut standalone, mut sampler) = if mode == "separate" {
        (Some(pass), GpuSceneSampler::new(&d, size, settings, 1)?)
    } else {
        (
            None,
            GpuSceneSampler::with_visibility(pass, settings, segments)?,
        )
    };
    if mode == "quad" {
        sampler.adaptive_budget_at(Some((1, 0.4)), FeedbackRate::Quad)?;
    }
    if mode == "adaptive" {
        sampler.adaptive_budget(Some((1, 0.4)))?;
    }
    if mode == "detail" {
        sampler.detail_budget(Some(1))?;
    }
    let mut gpu = Vec::new();
    let mut memory = timing::Memory::default();
    let mut wall = 0.;
    let last_frame = timing::last()? as u32;
    for number in 0..=last_frame {
        let start = Instant::now();
        let view = if mode != "stream" {
            view
        } else if number == 0 {
            source.queries(&mut live, flags)?
        } else {
            live.gpu_transforms(&rows)?
        };
        // Long soak runs must stay over the same finite receiver mesh.
        let sweep = number % (4 * w);
        let x = sweep.min(4 * w - sweep);
        let vp = Mat4::from_translation(Vec3::X * (x as f32 / w as f32));
        let first = standalone
            .as_mut()
            .map(|p| {
                p.run(
                    view,
                    PrimaryCamera {
                        view_projection: vp,
                        ..Default::default()
                    },
                )
            })
            .transpose()?;
        let second = sampler.run(
            view,
            CameraFrame {
                view_projection: vp,
                generation: 0,
                number,
                draws,
                candidates,
                allocation: None,
            },
        )?;
        let mut ms = 0.;
        for job in first.into_iter().chain([second]) {
            ms += job
                .wait_with_gpu_time()?
                .ok_or("no timestamp")?
                .as_secs_f64()
                * 1000.;
        }
        if number >= timing::WARMUP as u32 {
            wall += start.elapsed().as_secs_f64();
            gpu.push(ms);
            if let Some((a, b)) = start_bytes.zip(ctx.memory_usage()) {
                memory.observe(a.used_bytes, b.used_bytes);
            }
        }
    }
    let [p50, p95, p99] = timing::percentiles(&mut gpu);
    if let Some(texture) = sampler.allocation() {
        let allocation = d.read_f32(texture)?;
        println!(
            "draws={:.3}",
            allocation.iter().map(|a| f64::from(a[0])).sum::<f64>() / allocation.len() as f64
        );
    }
    let out = sampler.read()?;
    let aged = out.iter().filter(|v| v.age > 0).count();
    let active = out.iter().filter(|v| v.key.is_some()).count();
    println!("aged={aged} active={active}");
    if segments > 1 && (active == 0 || aged == 0) {
        return Err("no surviving multi-edge paths or no history reuse".into());
    }
    let mut hash = 0_u64;
    let mut worst = 0_f32;
    for e in &out {
        if e.rgb.into_iter().any(|x| !x.is_finite() || x < 0.)
            || !e.confidence.is_finite()
            || e.confidence <= 0.
        {
            return Err("invalid visibility or sample count".into());
        }
        // Multi-edge visibility is stochastic. Check the scalar invariant,
        // and include the entire replay identity and weight in comparisons.
        let error = if segments == 1 {
            (e.rgb[0] - 1.).abs()
        } else {
            for v in [
                e.key.map_or(0, |k| u64::from(k) + 1),
                u64::from(e.origin),
                u64::from(e.weight.to_bits()),
            ] {
                hash = hash.wrapping_mul(16_777_619) ^ v;
            }
            (e.rgb[0] - e.rgb[1]).abs().max((e.rgb[0] - e.rgb[2]).abs())
        };
        worst = worst.max(error);
        for v in e.rgb.into_iter().chain([e.confidence, e.age as f32]) {
            hash = hash.wrapping_mul(16_777_619) ^ u64::from(v.to_bits());
        }
    }
    println!(
        "Standard n=2 tris=4 fps={:.2} gpu={p50:.5} p95={p95:.5} p99={p99:.5} mem={:.2} hits={} hash={hash:016x} error={worst:.9}",
        gpu.len() as f64 / wall,
        memory.report(),
        out.len()
    );
    if worst > 1e-4 {
        return Err("visibility error exceeds 1e-4".into());
    }
    Ok(())
}
