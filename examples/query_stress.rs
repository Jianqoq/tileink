//! Reproducible, serialized query frames. Arguments: instances, triangles
//! per prototype (a square), moving instances, width, optional cumulative stage.
//! Use resident for GPU-authored transforms, full for all consumer stages
//! plus resident transforms. `TILEINK_QUERY_CAPTURE` exports raw RGBA32F planes.
#[cfg(tileink_native_runtime)]
#[path = "../tests/support/graphics.rs"]
mod graphics;
#[cfg(not(tileink_native_runtime))]
fn main() {}
#[cfg(tileink_native_runtime)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use std::time::Instant;
    use tileink::scene3d::{
        sampling::{SamplingDevice, scene::*},
        *,
    };
    let arg = |i, default| {
        std::env::args()
            .nth(i)
            .map_or(Ok(default), |s| s.parse::<usize>())
    };
    let count = arg(1, 100_000)?;
    let tris = arg(2, 1)?;
    let movers = arg(3, 1024)?.min(count);
    let w = u32::try_from(arg(4, 640)?)?;
    let h = w.checked_mul(9).ok_or("invalid resolution")? / 16;
    let side = tris.isqrt();
    if count == 0
        || count > 1 << 24
        || side * side != tris
        || !(1..=64).contains(&side)
        || !(16..=4096).contains(&w)
    {
        return Err("invalid stress dimensions".into());
    }
    let mut ctx = graphics::context()?;
    ctx.set_gpu_timing(true)?;
    let start_bytes = ctx.memory_usage();
    let dev = SamplingDevice::new(&ctx);
    let vertices = (0..tris)
        .flat_map(|k| {
            [[-0.3, -0.3], [0.3, -0.3], [0., 0.3]].map(move |[x, y]| {
                let u = (x + 0.5 + (k % side) as f32) / side as f32;
                let v = (y + 0.5 + (k / side) as f32) / side as f32;
                Vertex {
                    position: [u - 0.5, v - 0.5, 0.],
                    normal: [0., 0., 1.],
                    uv: [u, v],
                }
            })
        })
        .collect::<Vec<_>>();
    let mesh = Mesh::with_attributes(
        &ctx,
        &vertices,
        &(0..vertices.len() as u32).collect::<Vec<_>>(),
        &vec![pbr::Attributes::default(); vertices.len()],
    )?;
    let chain = LodChain::new(&mesh);
    let (atlas, up) = pbr::Atlas::upload(&ctx, [])?;
    up.wait()?;
    let width = (count as f32).sqrt().ceil() as usize;
    let step = 2. / width as f32;
    let mut work = (0..count)
        .map(|i| pbr::Instance {
            motion_id: i as u64 + 1,
            material: 0,
            geometry: &chain,
            model: Mat4::from_translation(
                Vec3::new((i % width) as f32 + 0.5, (i / width) as f32 + 0.5, 0.) * step
                    - Vec3::new(1., 1., -0.5),
            ) * Mat4::from_scale(Vec3::splat(step)),
        })
        .collect::<Vec<_>>();
    // Match the shader's multiplication by a reciprocal. Dividing per pixel
    // can move an origin by one ULP, changing coverage on microtriangles.
    let scale = [2. / w as f32, 2. / h as f32];
    let mut data = (0..w * h)
        .map(|i| {
            [
                ((i % w) as f32 + 0.5) * scale[0] - 1.,
                1. - ((i / w) as f32 + 0.5) * scale[1],
                0.,
                0.,
            ]
        })
        .collect::<Vec<_>>();
    data.resize(data.len() * 2, [0., 0., 1., 1.]);
    let rays = dev.upload([w, 2 * h], &data)?;
    let mut q = GpuQueries::new(&dev, [w, h])?;
    let phase = std::env::args().nth(5).unwrap_or_default();
    let resident = phase == "resident" || phase == "full";
    if !matches!(
        phase.as_str(),
        "" | "resident" | "primary" | "surface" | "material" | "motion" | "debug" | "full"
    ) {
        return Err("unknown stage".into());
    }
    let debug = phase == "debug";
    let motion = phase == "motion" || debug || phase == "full";
    let material = phase == "material" || motion;
    let surface = phase == "surface" || material;
    let primary = phase == "primary" || surface;
    let mut animation = Vec::new();
    if resident {
        let stride = count.div_ceil(1024) * 1024;
        for z in [0.5036, 0.5] {
            let mut rows = vec![[0.; 4]; stride * 3];
            for (i, item) in work.iter().enumerate() {
                for j in 0..3 {
                    rows[stride * j + i] = item.model.row(j).to_array();
                }
                if i < movers {
                    rows[2 * stride + i][3] = z;
                }
            }
            animation.push(dev.upload([1024, (stride / 1024 * 3) as u32], &rows)?);
        }
    }
    let mut vis = primary
        .then(|| GpuVisibility::new(&dev, [w, h]))
        .transpose()?;
    if surface && let Some(p) = &mut vis {
        p.enable_surfaces()?;
    }
    if material && let Some(p) = &mut vis {
        p.set_materials(&atlas, &[pbr::Material::default()])?;
    }
    if motion && let Some(p) = &mut vis {
        p.enable_motion();
    }
    if debug && let Some(p) = &mut vis {
        p.inspect(Some(sampling::scene::DebugView::Barycentrics))?;
    }
    let mut reference = None;
    for mode in [TlasMode::Standard, TlasMode::Partitioned] {
        if mode == TlasMode::Partitioned && !dev.supports_partitioned_queries() {
            continue;
        }
        let mut cache = QueryCache::new(&dev);
        cache.policy.tlas.mode = mode;
        let mut gpu = vec![];
        let mut wall = 0.;
        let mut peak = 0;
        for i in 0..37 {
            let start = Instant::now();
            if !resident {
                for item in work.iter_mut().take(movers) {
                    item.model.w_axis.z = 0.5 + i as f32 * 0.0001;
                }
            }
            let scene = pbr::Scene {
                instances: &work,
                materials: &[pbr::Material::default()],
                atlas: &atlas,
                msaa: Msaa::Off,
                max_error_pixels: 0.,
                max_transparent_layers: 1,
            };
            let v = if resident && i > 0 {
                cache.gpu_transforms(&animation[i % 2])?
            } else {
                scene.queries(&mut cache, |_| QueryFlags::default())?
            };
            let job = if let Some(p) = &mut vis {
                p.run(v, PrimaryCamera::default())?
            } else {
                q.run(v, &rays, 255)?
            };
            let t = job
                .wait_with_gpu_time()?
                .ok_or("missing timestamps")?
                .as_secs_f64()
                * 1000.;
            if i >= 6 {
                wall += start.elapsed().as_secs_f64();
                gpu.push(t);
                if let Some((a, b)) = start_bytes.zip(ctx.memory_usage()) {
                    peak = peak.max(b.used_bytes.saturating_sub(a.used_bytes));
                }
            }
            if i == 36 {
                gpu.sort_by(f64::total_cmp);
                let out = dev.read_f32(
                    vis.as_ref()
                        .map_or_else(|| q.texture(), GpuVisibility::hits),
                )?;
                let mut hits = 0;
                let pixels = (w * h) as usize;
                for (idx, raw) in out[..pixels].iter().enumerate() {
                    let hit = if primary {
                        [
                            out[pixels + idx][0] + 1.,
                            out[pixels + idx][1] + 1.,
                            raw[3],
                            out[3 * pixels + idx][3],
                        ]
                    } else {
                        *raw
                    };
                    if hit[3] == 1. {
                        hits += 1;
                        let expected = if hit[0] as usize <= movers {
                            0.5036
                        } else {
                            0.5
                        };
                        if (hit[2] - expected).abs() > 0.00001 {
                            return Err("incorrect distance".into());
                        }
                    }
                }
                if hits == 0 {
                    return Err("empty stress test".into());
                }
                if primary {
                    let mut max_motion = 0_f32;
                    for idx in 0..pixels {
                        if out[idx + 3 * pixels][3] == 1. {
                            let velocity = out[idx + 2 * pixels];
                            if motion && (!velocity[0].is_finite() || !velocity[1].is_finite()) {
                                return Err("nonfinite motion".into());
                            }
                            max_motion = max_motion.max(velocity[0].abs()).max(velocity[1].abs());
                        }
                    }
                    if motion && max_motion > 0.001 {
                        return Err("unexpected lateral motion in orthographic camera".into());
                    }
                    if let Some(prefix) = std::env::var_os("TILEINK_QUERY_CAPTURE") {
                        let file = std::path::PathBuf::from(prefix)
                            .with_extension(format!("{mode:?}.bin"));
                        std::fs::write(file, bytemuck::cast_slice(&out))?;
                    }
                    println!("max_xy={max_motion:.8}");
                }
                if reference.as_ref().is_some_and(|prior| prior != &out) {
                    return Err("mismatching hit records".into());
                }
                let hash = out.iter().flatten().fold(0u64, |a, f| {
                    a.wrapping_mul(16_777_619) ^ u64::from(f.to_bits())
                });
                reference = Some(out);
                println!(
                    "{mode:?} n={count} tris={} fps={:.2} gpu={:.5} p95={:.5} AS={:.3} mem={:.2} hits={hits} hash={hash:016x} upload={}",
                    v.triangle_count(),
                    31. / wall,
                    gpu[15],
                    gpu[29],
                    v.acceleration_bytes().total() as f64 / 1_048_576.,
                    peak as f64 / 1_048_576.,
                    v.stats().upload_bytes
                );
            }
        }
    }
    Ok(())
}
