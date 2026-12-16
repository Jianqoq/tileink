//! Real insertions and removals, including both sides of the journal limit.
//! Keys are managed by the host. Geometry, native builds and traversal stay resident.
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
        sampling::{SamplingDevice, scene::*},
        *,
    };
    const SIDE: usize = 512;
    const N: usize = SIDE * SIDE;
    const BURST: usize = N / 16;
    let mut ctx = graphics::context()?;
    ctx.set_gpu_timing(true)?;
    let start_mem = ctx.memory_usage();
    let d = SamplingDevice::new(&ctx);
    let vertices = [[-0.4, -0.4], [0.4, -0.4], [0.0, 0.4]].map(|[x, y]| Vertex {
        position: [x, y, 0.],
        normal: [0., 0., 1.],
        uv: [0.; 2],
    });
    let mesh = Mesh::new(&ctx, &vertices, &[0, 1, 2])?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let instance = |i: usize| {
        let step = 2. / SIDE as f32;
        let center = Vec3::new((i % SIDE) as f32 + 0.5, (i / SIDE) as f32 + 0.5, 0.) * step
            - Vec3::new(1., 1., -0.5);
        SceneInstance {
            geometry: &chain,
            albedo: &tex,
            tint: [1.; 4],
            model: Mat4::from_translation(center) * Mat4::from_scale(Vec3::splat(step)),
        }
    };
    let mut scene = Scene3D::new(&ctx);
    for i in 0..N {
        scene.set(i as u64, instance(i))?;
    }
    for mode in [TlasMode::Standard, TlasMode::Partitioned] {
        if mode == TlasMode::Partitioned && !d.supports_partitioned_queries() {
            continue;
        }
        let mut cache = QueryCache::new(&d);
        cache.policy.min_capacity = N;
        cache.policy.tlas.mode = mode;
        let mut pass = GpuVisibility::new(&d, [SIDE as u32; 2])?;
        let mut times = vec![];
        let mut wall = 0.;
        let mut memory = timing::Memory::default();
        let last_frame = timing::last()?;
        for i in 0..=last_frame {
            let start = Instant::now();
            let count = if i % 2 == 1 { N - BURST } else { N };
            if i > 0 {
                for index in N - BURST..N {
                    if count == N {
                        scene.set(index as u64, instance(index))?;
                    } else if !scene.remove(index as u64) {
                        return Err("missing removal".into());
                    }
                }
            }
            let view = scene.tracked_queries(&mut cache)?;
            let job = pass.run(view, PrimaryCamera::default())?;
            let ms = job.wait_with_gpu_time()?.ok_or("timestamps")?.as_secs_f64() * 1000.;
            if i >= timing::WARMUP {
                wall += start.elapsed().as_secs_f64();
                times.push(ms);
                if let Some((x, y)) = start_mem.zip(ctx.memory_usage()) {
                    memory.observe(x.used_bytes, y.used_bytes);
                }
            }
            if i + 1 >= last_frame {
                let out = d.read_f32(pass.hits())?;
                for (p, r) in out[..N].iter().enumerate() {
                    let key = (SIDE - 1 - p / SIDE) * SIDE + p % SIDE;
                    let valid = out[3 * N + p][3] > 0.;
                    if valid != (key < count)
                        || (valid
                            && (!r[3].is_finite()
                                || (r[3] - 0.5).abs() > 1e-6
                                || view.instance_id(1 + out[N + p][0] as u32) != Some(key as u64)))
                    {
                        return Err(format!(
                            "membership {p} {r:?} valid={valid} n={count} slot={:?}",
                            out[N + p]
                        )
                        .into());
                    }
                }
                println!(
                    "count={count} checked={} writes={}",
                    view.stats().checked_instances,
                    view.stats().instance_writes
                );
            }
        }
        let [p50, p95, p99] = timing::percentiles(&mut times);
        println!(
            "{mode:?} fps={:.2} gpu={p50:.5} p95={p95:.5} p99={p99:.5} mem={:.2} hits={N}",
            times.len() as f64 / wall,
            memory.report()
        );
    }
    Ok(())
}
