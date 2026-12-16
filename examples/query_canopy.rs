//! Dense procedural leaves with a shared, animated BLAS. Each leaf has its
//! own depth, so primary hit distance and projected velocity have analytic
//! checks independent of the hardware intersection implementation.
#[cfg(tileink_native_runtime)]
#[path = "query_canopy/foliage.rs"]
mod foliage;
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
        deform::{Deformer, Pose},
        sampling::{SamplingDevice, scene::*},
        *,
    };
    let w = std::env::args()
        .nth(1)
        .map_or(Ok(1920), |s| s.parse::<u32>())?;
    if !(16..=4096).contains(&w) {
        return Err("invalid width".into());
    }
    let h = w * 9 / 16;
    let mut ctx = graphics::context()?;
    ctx.set_gpu_timing(true)?;
    let mem = ctx.memory_usage();
    let d = SamplingDevice::new(&ctx);
    let (vertices, indices, skin, deltas) = foliage::build();
    let mesh = Mesh::new(&ctx, &vertices, &indices)?;
    let attributes = vec![pbr::Attributes::default(); vertices.len()];
    let (driver, up) = Deformer::upload(&ctx, &vertices, &attributes, &skin, &deltas)?;
    up.wait()?;
    let stream = driver.stream()?;
    let chain = LodChain::new(&mesh).with_stream(&stream, None)?;
    let tex = ctx.create_texture(1, 1)?;
    // Pass "journal" to measure CPU instance invalidation instead. The
    // resident variant uploads fixed trunk transforms once, then the GPU
    // propagates the changed skeletal stream to every affected instance.
    let resident = match std::env::args().nth(2).as_deref() {
        None | Some("resident") => true,
        Some("journal") => false,
        _ => return Err("expected resident or journal".into()),
    };
    let mut source = Scene3D::new(&ctx);
    let side = 256usize;
    let step = 2. / side as f32;
    let mut rows = vec![[0.; 4]; 3 * side * side];
    for i in 0..side * side {
        let center = Vec3::new((i % side) as f32 + 0.5, (i / side) as f32 + 0.5, 0.) * step
            - Vec3::new(1., 1., -0.5);
        let model = Mat4::from_translation(center) * Mat4::from_scale(Vec3::splat(step));
        for j in 0..3 {
            rows[i + j * side * side] = model.row(j).to_array();
        }
        source.set(
            i as u64,
            SceneInstance {
                geometry: &chain,
                albedo: &tex,
                tint: [1.; 4],
                model,
            },
        )?;
    }
    let transforms = resident
        .then(|| d.upload([side as u32, 3 * side as u32], &rows))
        .transpose()?;
    let mut reference = None;
    for mode in [TlasMode::Standard, TlasMode::Partitioned] {
        if mode == TlasMode::Partitioned && !d.supports_partitioned_queries() {
            continue;
        }
        let mut cache = QueryCache::new(&d);
        cache.policy.tlas.mode = mode;
        let mut vis = GpuVisibility::new(&d, [w, h])?;
        vis.enable_motion();
        let mut gpu = vec![];
        let mut memory = timing::Memory::default();
        let mut wall = 0.;
        let last_frame = timing::last()?;
        for frame in 0..=last_frame {
            let start = Instant::now();
            let swing = if frame % 2 == 0 { 1. } else { -1. };
            let pose = Pose {
                joints: vec![
                    Mat4::IDENTITY,
                    Mat4::from_translation(Vec3::X * (swing * 0.04)),
                ],
                inverse_bind: vec![Mat4::IDENTITY; 2],
                inverse_mesh: Mat4::IDENTITY,
                weights: vec![swing],
            };
            let deform = driver.evaluate(&pose, &stream)?;
            let v = if let Some(t) = &transforms
                && frame > 0
            {
                cache.gpu_transforms(t)?
            } else {
                source.tracked_queries(&mut cache)?
            };
            let job = vis.run(v, PrimaryCamera::default())?;
            let mut time = 0.;
            for j in [deform, job] {
                time += j.wait_with_gpu_time()?.ok_or("no timestamp")?.as_secs_f64() * 1000.;
            }
            if frame >= timing::WARMUP {
                wall += start.elapsed().as_secs_f64();
                gpu.push(time);
                if let Some((a, b)) = mem.zip(ctx.memory_usage()) {
                    memory.observe(a.used_bytes, b.used_bytes);
                }
            }
        }
        let [p50, p95, p99] = timing::percentiles(&mut gpu);
        let out = d.read_f32(vis.hits())?;
        let pixels = (w * h) as usize;
        let mut hits = 0;
        let mut err = 0f32;
        let mut velocity = 0f32;
        let mut hash = 0u64;
        for (i, hit) in out[..pixels].iter().enumerate() {
            if out[i + 3 * pixels][3] == 0. {
                continue;
            }
            hits += 1;
            let id = out[i + pixels];
            let primitive = id[1] as u32;
            let z = 0.5 + step * (primitive / 2) as f32 / 128.;
            let mv = out[i + 2 * pixels];
            if primitive >= 128 || !hit[3].is_finite() || !mv[0].is_finite() || !mv[1].is_finite() {
                return Err("invalid leaf".into());
            }
            err = err.max((hit[3] - z).abs());
            let tip = if primitive.is_multiple_of(2) {
                id[2] * 0.4 + id[3]
            } else {
                1. - 0.6 * id[2] - id[3]
            };
            velocity = velocity
                .max((mv[1] - 0.02 * step * h as f32).abs())
                .max((mv[0] + tip * 0.04 * step * w as f32).abs());
            for f in [i as u32, id[0] as u32, primitive] {
                hash = hash.wrapping_mul(16_777_619) ^ u64::from(f);
            }
        }
        println!(
            "{mode:?} n={} tris={} fps={:.2} gpu={p50:.5} p95={p95:.5} p99={p99:.5} mem={:.2} hits={hits} hash={hash:016x} error={err:.9} velocity={velocity:.7}",
            side * side,
            side * side * 128,
            gpu.len() as f64 / wall,
            memory.report()
        );
        if hits == 0
            || err > 1e-5
            || velocity > 0.001
            || reference.replace(hash).is_some_and(|a| a != hash)
        {
            return Err("leaf verification failed".into());
        }
    }
    Ok(())
}
