//! 100 independently indexed 1000x500 quad grids. Each slope is distinct.
//! This measures resident triangles, not the instance multiplier. Use a
//! smaller even grid width on low-memory devices. Argument 2 controls raster width.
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
    use tileink::scene3d::{
        sampling::{SamplingDevice, scene::*},
        *,
    };
    let side = std::env::args()
        .nth(1)
        .map_or(Ok(1000), |v| v.parse::<u32>())?;
    if !(2..=2000).contains(&side) || !side.is_multiple_of(2) {
        return Err("expected even width in 2..2000".into());
    }
    let mut ctx = graphics::context()?;
    ctx.set_gpu_timing(true)?;
    let mem = ctx.memory_usage();
    let dev = SamplingDevice::new(&ctx);
    let stride = side + 1;
    let indices = (0..side * side / 2)
        .flat_map(|t| {
            let a = t / side * stride + t % side;
            [a, a + 1, a + stride, a + 1, a + stride + 1, a + stride]
        })
        .collect::<Vec<_>>();
    let mut meshes = Vec::new();
    for j in 0..100 {
        let v = (0..stride * (side / 2 + 1))
            .map(|i| {
                let u = (i % stride) as f32 / side as f32;
                let y = (i / stride) as f32 * 2. / side as f32;
                Vertex {
                    position: [u, y, u * j as f32 * 0.0001],
                    normal: [0., 0., 1.],
                    uv: [u, y],
                }
            })
            .collect::<Vec<_>>();
        meshes.push(Mesh::new(&ctx, &v, &indices)?);
    }
    let chains = meshes.iter().map(LodChain::new).collect::<Vec<_>>();
    let tex = ctx.create_texture(1, 1)?;
    let item = |i: usize, z: f32| SceneInstance {
        geometry: &chains[i],
        albedo: &tex,
        tint: [1.; 4],
        model: Mat4::from_translation(Vec3::new((i % 10) as f32, (i / 10) as f32, z)),
    };
    let w = std::env::args()
        .nth(2)
        .map_or(Ok(640), |s| s.parse::<u32>())?;
    if !(16..=4096).contains(&w) {
        return Err("invalid width".into());
    }
    let h = w * 9 / 16;
    let mut data = (0..w * h)
        .map(|i| {
            [
                ((i % w) as f32 + 0.5) * 10. / w as f32,
                ((i / w) as f32 + 0.5) * 10. / h as f32,
                0.,
                0.,
            ]
        })
        .collect::<Vec<_>>();
    data.resize(2 * data.len(), [0., 0., 1., 1.]);
    let rays = dev.upload([w, h * 2], &data)?;
    let mut queries = GpuQueries::new(&dev, [w, h])?;
    let mut reference = None;
    for mode in [TlasMode::Standard, TlasMode::Partitioned] {
        if mode == TlasMode::Partitioned && !dev.supports_partitioned_queries() {
            continue;
        }
        let mut cache = QueryCache::new(&dev);
        cache.policy.tlas.mode = mode;
        cache.policy.tlas.group_size = 8;
        let mut scene = Scene3D::new(&ctx);
        for i in 0..100 {
            scene.set(i as u64, item(i, 0.5))?;
        }
        let mut times = Vec::new();
        let mut wall = 0.;
        let mut memory = timing::Memory::default();
        let last_frame = timing::last()?;
        for frame in 0..=last_frame {
            let now = std::time::Instant::now();
            scene.set(0, item(0, 0.5036 + (frame % 12) as f32 * 0.0001))?;
            let v = scene.tracked_queries(&mut cache)?;
            let t = queries
                .run(v, &rays, 255)?
                .wait_with_gpu_time()?
                .ok_or("no GPU time")?
                .as_secs_f64()
                * 1000.;
            if frame >= timing::WARMUP {
                wall += now.elapsed().as_secs_f64();
                times.push(t);
                if let Some((a, b)) = mem.zip(ctx.memory_usage()) {
                    memory.observe(a.used_bytes, b.used_bytes);
                }
            }
            if frame == last_frame {
                let [p50, p95, p99] = timing::percentiles(&mut times);
                let out = dev.read_f32(queries.texture())?;
                // Store all three planes for exact comparisons outside the timed loop.
                if reference.is_none()
                    && let Some(path) = std::env::var_os("TILEINK_QUERY_CAPTURE")
                {
                    std::fs::write(path, bytemuck::cast_slice(&out))?;
                }
                let mut error = 0_f32;
                for (hit, ray) in out[..(w * h) as usize].iter().zip(&data) {
                    let index = ray[0].floor() + 10. * ray[1].floor();
                    let z = if index == 0. {
                        0.5036
                    } else {
                        0.5 + index * ray[0].fract() * 0.0001
                    };
                    if hit[3] != 1. || hit[0] != index + 1. || !hit[2].is_finite() {
                        return Err("invalid unique hit".into());
                    }
                    error = error.max((hit[2] - z).abs());
                }
                if error > 1e-5 {
                    return Err("distance exceeds tolerance".into());
                }
                if reference.as_ref().is_some_and(|a| a != &out) {
                    return Err("inconsistent unique mesh hits".into());
                }
                let hash = out.iter().flatten().fold(0u64, |a, f| {
                    a.wrapping_mul(16_777_619) ^ u64::from(f.to_bits())
                });
                reference = Some(out);
                println!(
                    "{mode:?} n=100 tris={} fps={:.2} gpu={p50:.5} p95={p95:.5} p99={p99:.5} AS={:.3} mem={:.2} hits={} hash={hash:016x} upload={} error={error:.9}",
                    v.triangle_count(),
                    times.len() as f64 / wall,
                    v.acceleration_bytes().total() as f64 / 1_048_576.,
                    memory.report(),
                    w * h,
                    v.stats().upload_bytes
                );
            }
        }
    }
    Ok(())
}
