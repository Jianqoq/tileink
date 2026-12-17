//! Static GLB geometry replay for the GPU sampling front end. Bake the
//! selected scene into one normalized mesh to test large, non-procedural
//! BLASes. Instancing and deformation are measured by `query_flight`.
#[cfg(tileink_native_runtime)]
#[path = "../tests/support/graphics.rs"]
mod graphics;
#[cfg(tileink_native_runtime)]
#[path = "query_support/timing.rs"]
mod timing;
#[cfg(not(tileink_native_runtime))]
fn main() {}
#[cfg(tileink_native_runtime)]
#[path = "query_support/asset.rs"]
mod asset;
#[cfg(tileink_native_runtime)]
fn main() -> asset::Result<()> {
    use tileink::scene3d::{
        sampling::{
            SamplingDevice,
            restir::{Settings, Strategy},
            scene::*,
        },
        *,
    };
    let path = std::env::args()
        .nth(1)
        .ok_or("expected path to static GLB")?;
    let data = asset::Geometry::open(&path)?;
    let mut ctx = graphics::context()?;
    ctx.set_gpu_timing(true)?;
    let mem = ctx.memory_usage();
    let dev = SamplingDevice::new(&ctx);
    let mesh = Mesh::new(&ctx, &data.vertices, &data.indices)?;
    let geometry = LodChain::new(&mesh);
    let albedo = ctx.create_texture(1, 1)?;
    let mut scene = Scene3D::new(&ctx);
    scene.set(
        0,
        SceneInstance {
            geometry: &geometry,
            albedo: &albedo,
            model: Mat4::IDENTITY,
            tint: [1.; 4],
        },
    )?;
    let mut cache = QueryCache::new(&dev);
    let view = scene.queries(&mut cache, |_| QueryFlags {
        mask: 1,
        endpoints: true,
    })?;
    let [w, h] = [1920, 1080];
    let mut sampler = GpuSceneSampler::new(&dev, [w, h], Settings::new(Strategy::Direct), 1)?;
    let mut memory = timing::Memory::default();
    let mut times = Vec::new();
    let mut wall = 0.;
    for frame in 0..=timing::last()? {
        let begin = std::time::Instant::now();
        let x = [0., 0.02, 0., -0.02][frame % 4];
        let elapsed = sampler
            .run(
                view,
                CameraFrame {
                    number: frame as u32,
                    generation: 0,
                    view_projection: Mat4::from_translation(Vec3::X * x),
                    draws: 2,
                    candidates: 1,
                    allocation: None,
                },
            )?
            .wait_with_gpu_time()?
            .ok_or("missing GPU time")?;
        if frame >= timing::WARMUP {
            wall += begin.elapsed().as_secs_f64();
            times.push(elapsed.as_secs_f64() * 1000.);
            if let Some((a, b)) = mem.zip(ctx.memory_usage()) {
                memory.observe(a.used_bytes, b.used_bytes);
            }
        }
    }
    // The final camera is the identity. Check every hit against both the
    // original primitive and its independent pixel-center projection.
    let out = dev.read_f32(sampler.receivers().ok_or("missing receiver image")?)?;
    let estimates = sampler.read()?;
    let n = estimates.len();
    let mut error = 0f32;
    let mut hits = 0;
    let mut hash = 0u64;
    for (i, s) in estimates.iter().enumerate() {
        let [x, y, z, hit] = out[i + 3 * n];
        if !s.rgb.iter().all(|v| v.is_finite() && *v >= 0.) {
            return Err("invalid estimate".into());
        }
        if hit == 0. {
            if s.key.is_some() {
                return Err("sample selected on miss".into());
            }
            continue;
        }
        let position = Vec3::new(x, y, z);
        if !position.is_finite() || !out[i][3].is_finite() {
            return Err("invalid position".into());
        }
        let id = out[i + n];
        let reference = data.position(id)?;
        let px = Vec3::new(
            (2. * (i % w as usize) as f32 + 1.) / w as f32 - 1.,
            1. - (2. * (i / w as usize) as f32 + 1.) / h as f32,
            out[i][3],
        );
        error = error
            .max((reference - position).abs().max_element())
            .max((px - position).abs().max_element());
        hits += 1;
        hash = hash.wrapping_mul(16_777_619) ^ u64::from(id[1].to_bits()) ^ i as u64;
    }
    let [gpu, p95, p99] = timing::percentiles(&mut times);
    println!(
        "tris={} fps={:.2} gpu={gpu:.5} p95={p95:.5} p99={p99:.5} mem={:.2} hits={hits} hash={hash:016x} error={error:.9}",
        data.indices.len() / 3,
        times.len() as f64 / wall,
        memory.report()
    );
    if hits == 0 || error > 1e-5 {
        return Err("GLB reconstruction error".into());
    }
    Ok(())
}
