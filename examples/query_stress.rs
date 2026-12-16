//! Reproducible, serialized query frames. Arguments: instances, triangles
//! per prototype (a square), moving instances, width, optional cumulative stage.
//! Select tlas or ptlas in argument 6 to isolate a layout per process.
//! For sparse and queue cases argument 7 sets the stride between active rays.
//! Argument 8 selects opposed, scatter or masked (scatter with an alpha test).
//! Use resident for GPU-authored transforms, full for all consumer stages
//! plus resident transforms or compact for packed attributes and core material.
//! `TILEINK_QUERY_CAPTURE` exports raw RGBA32F planes.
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
    let phase = std::env::args().nth(5).unwrap_or_default();
    let world = phase == "world";
    let anchor = glam::DVec3::new(1e9, -1e9, 1e9);
    let origin = SceneOrigin::near(anchor, 256.)?;
    let compact = phase == "compact" || world;
    let resident = matches!(phase.as_str(), "cycle" | "dirty" | "resident" | "full") || compact;
    if !matches!(
        phase.as_str(),
        "" | "compact"
            | "world"
            | "sparse"
            | "queue"
            | "core"
            | "packed"
            | "edits"
            | "resident"
            | "dirty"
            | "cycle"
            | "primary"
            | "surface"
            | "material"
            | "motion"
            | "debug"
            | "full"
    ) {
        return Err("unknown stage".into());
    }
    let debug = phase == "debug";
    let motion = phase == "motion" || debug || phase == "full" || compact;
    let material = phase == "core" || phase == "material" || motion;
    let surface = phase == "packed" || phase == "surface" || material;
    let primary = phase == "primary" || surface;
    // Primary visibility generates its own rays. Keep the explicit ray
    // texture and query output out of the measured primary workload.
    let sparse = matches!(phase.as_str(), "sparse" | "queue");
    let stride = if sparse { arg(7, 16)? } else { 1 };
    let pattern = std::env::args().nth(8);
    let masked = pattern.as_deref() == Some("masked");
    let (opposed, scatter) = match pattern.as_deref() {
        None => (false, false),
        Some("opposed") if sparse => (true, false),
        Some("scatter" | "masked") if sparse => (true, true),
        _ => return Err("expected opposed, scatter or masked in sparse or queue mode".into()),
    };
    if stride == 0 {
        return Err("ray stride cannot be zero".into());
    }
    let reverse = |i: usize| opposed && (i / stride) % 2 == 1;
    let mut explicit = if primary {
        None
    } else {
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
        if sparse {
            let (origins, directions) = data.split_at_mut((w * h) as usize);
            for (i, ray) in directions.iter_mut().enumerate() {
                if !i.is_multiple_of(stride) {
                    ray[2] = 0.;
                } else if reverse(i) {
                    origins[i][2] = 1.;
                    ray[2] = -1.;
                } else if (i / stride).is_multiple_of(2) {
                    ray[3] = 2.;
                }
                if scatter && ray[2] != 0. {
                    // Vary direction while keeping the unanimated hit point.
                    let sign = if i / stride % 4 < 2 { -1. } else { 1. };
                    let axis = (i / stride / 4) % 3;
                    if axis < 2 {
                        ray[axis] = 1.25 * sign;
                        origins[i][axis] -= 0.5 * ray[axis];
                    }
                }
            }
        }
        Some((
            GpuQueries::new(&dev, [w, h])?,
            dev.upload_reusable([w, 2 * h], &data)?,
        ))
    };
    let mut animation = Vec::new();
    if resident {
        let stride = count.div_ceil(1024) * 1024;
        for z in [0.5036, 0.5] {
            let planes = if world { 4 } else { 3 };
            let mut rows = vec![[0.; 4]; stride * planes];
            for (i, item) in work.iter().enumerate() {
                for j in 0..3 {
                    rows[stride * j + i] = item.model.row(j).to_array();
                }
                if i < movers {
                    rows[2 * stride + i][3] = z;
                }
            }
            if world {
                for (i, item) in work.iter().enumerate() {
                    let mut m = item.model.as_dmat4();
                    m.w_axis.z = f64::from(rows[2 * stride + i][3]);
                    m.w_axis += anchor.extend(0.);
                    for (j, row) in SceneOrigin::world_rows(m)?.into_iter().enumerate() {
                        rows[stride * j + i] = row;
                    }
                }
            }
            animation.push(dev.upload([1024, (stride / 1024 * planes) as u32], &rows)?);
        }
    }
    let dirty = if phase == "dirty" {
        let width = movers.clamp(1, 1024);
        let height = movers.max(1).div_ceil(width);
        let list: Vec<_> = (0..width * height)
            .map(|i| [if i < movers { i as f32 } else { -1. }, 0., 0., 0.])
            .collect();
        Some(dev.upload([width as u32, height as u32], &list)?)
    } else {
        None
    };
    let mut vis = primary
        .then(|| GpuVisibility::new(&dev, [w, h]))
        .transpose()?;
    if surface && let Some(p) = &mut vis {
        p.set_packed_surfaces(phase == "packed" || compact)?;
    }
    if material && let Some(p) = &mut vis {
        if phase == "core" || compact {
            p.request_materials(
                &atlas,
                &[pbr::Material::default()],
                sampling::scene::MaterialOutput::Core,
                None,
            )?;
        } else {
            p.set_materials(&atlas, &[pbr::Material::default()])?;
        }
    }
    if motion && let Some(p) = &mut vis {
        p.enable_motion();
    }
    if debug && let Some(p) = &mut vis {
        p.inspect(Some(sampling::scene::DebugView::Barycentrics))?;
    }
    let mut reference = None;
    let mut first_material = None;
    let modes: &[_] = match std::env::args().nth(6).as_deref() {
        Some("tlas") => &[TlasMode::Standard],
        Some("ptlas") => &[TlasMode::Partitioned],
        None => &[TlasMode::Standard, TlasMode::Partitioned],
        _ => return Err("expected tlas or ptlas".into()),
    };
    for &mode in modes {
        if mode == TlasMode::Partitioned && !dev.supports_partitioned_queries() {
            if modes.len() == 1 {
                return Err("partitioned queries unavailable".into());
            }
            continue;
        }
        let mut cache = QueryCache::new(&dev);
        cache.policy.tlas.mode = mode;
        let mut gpu = vec![];
        let mut wall = 0.;
        let mut memory = timing::Memory::default();
        let last_frame = timing::last()?;
        for i in 0..=last_frame {
            let start = Instant::now();
            if !resident {
                for item in work.iter_mut().take(movers) {
                    item.model.w_axis.z = 0.5036 + (i % 12) as f32 * 0.0001;
                }
            }
            let scene = pbr::Scene {
                instances: &work,
                materials: &[pbr::Material {
                    cutoff: masked.then_some(0.5),
                    ..Default::default()
                }],
                atlas: &atlas,
                msaa: Msaa::Off,
                max_error_pixels: 0.,
                max_transparent_layers: 1,
            };
            let v = if resident && i > 0 {
                if world {
                    cache.gpu_world_transforms(&animation[i % 2], origin, None)?
                } else if let Some(list) = &dirty {
                    cache.gpu_dirty_transforms(&animation[i % 2], list)?
                } else {
                    cache.gpu_transforms(
                        &animation[if phase == "cycle" && i % 12 >= 6 {
                            0
                        } else {
                            i % 2
                        }],
                    )?
                }
            } else if phase == "edits" && i > 0 {
                cache.edit_transforms(
                    work.iter()
                        .take(movers)
                        .enumerate()
                        .map(|(slot, item)| (slot, item.model)),
                )?
            } else {
                scene.queries(&mut cache, |_| QueryFlags::default())?
            };
            let job = if let Some(p) = &mut vis {
                p.run(v, PrimaryCamera::default())?
            } else {
                let (q, rays) = explicit.as_mut().ok_or("missing explicit rays")?;
                if phase == "queue" {
                    q.run_queued(v, rays, 255, 1.)?
                } else {
                    q.run(v, rays, 255)?
                }
            };
            let t = job
                .wait_with_gpu_time()?
                .ok_or("missing timestamps")?
                .as_secs_f64()
                * 1000.;
            assert_eq!(v.tlas_mode(), mode);
            if i >= timing::WARMUP {
                wall += start.elapsed().as_secs_f64();
                gpu.push(t);
                if let Some((a, b)) = start_bytes.zip(ctx.memory_usage()) {
                    memory.observe(a.used_bytes, b.used_bytes);
                }
            }
            if i == last_frame {
                let [p50, p95, p99] = timing::percentiles(&mut gpu);
                let result = if let Some(p) = &vis {
                    p.hits()
                } else {
                    explicit
                        .as_ref()
                        .ok_or("missing explicit rays")?
                        .0
                        .texture()
                };
                let out = dev.read_f32(result)?;
                let mut hits = 0;
                let mut error = 0f32;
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
                        let expected = if reverse(idx) {
                            1. - expected
                        } else {
                            expected
                        };
                        error = error.max((hit[2] - expected).abs());
                        if !hit[2].is_finite() || (hit[2] - expected).abs() > 0.00001 {
                            return Err("incorrect distance".into());
                        }
                    }
                }
                if hits == 0 {
                    return Err("empty stress test".into());
                }
                if motion {
                    let mut max_motion = 0_f32;
                    let mut position_error = 0_f64;
                    for idx in 0..pixels {
                        if out[idx + 3 * pixels][3] == 1. {
                            // Decode the actual fourth plane independently of
                            // the motion plane. Identity orthographic projection
                            // maps pixel centres directly to scene coordinates.
                            let p = out[idx + 3 * pixels];
                            let x = (idx % w as usize) as f64;
                            let y = (idx / w as usize) as f64;
                            let expected = [
                                (2. * x + 1.) / f64::from(w) - 1.,
                                1. - (2. * y + 1.) / f64::from(h),
                                f64::from(out[idx][3]),
                            ];
                            for (v, e) in p.into_iter().zip(expected) {
                                if !v.is_finite() {
                                    return Err("nonfinite position".into());
                                }
                                position_error = position_error.max((f64::from(v) - e).abs());
                            }
                            let velocity = out[idx + 2 * pixels];
                            if !velocity[0].is_finite() || !velocity[1].is_finite() {
                                return Err("nonfinite motion".into());
                            }
                            max_motion = max_motion.max(velocity[0].abs()).max(velocity[1].abs());
                        }
                    }
                    if max_motion > 0.001 {
                        return Err("unexpected lateral motion in orthographic camera".into());
                    }
                    println!("velocity={max_motion:.8} position={position_error:.10}");
                    if position_error > 1e-5 {
                        return Err("incorrect reconstructed position".into());
                    }
                }
                if primary && let Some(prefix) = std::env::var_os("TILEINK_QUERY_CAPTURE") {
                    let file =
                        std::path::PathBuf::from(prefix).with_extension(format!("{mode:?}.bin"));
                    std::fs::write(file, bytemuck::cast_slice(&out))?;
                }
                if reference.as_ref().is_some_and(|prior| prior != &out) {
                    return Err("mismatching hit records".into());
                }
                let hash = out.iter().flatten().fold(0u64, |a, f| {
                    a.wrapping_mul(16_777_619) ^ u64::from(f.to_bits())
                });
                if let Some(t) = vis.as_ref().and_then(GpuVisibility::materials) {
                    // Check every field outside the timed interval, including zeroed misses.
                    let values = dev.read_f32(t)?;
                    let stride = t.size().0 as usize;
                    let tiles = stride / w as usize;
                    let mut digest = 0u64;
                    for (idx, pos) in out[3 * pixels..].iter().enumerate() {
                        let i = idx / w as usize * stride + idx % w as usize;
                        for tile in 0..tiles * tiles {
                            let v = values[i
                                + tile % tiles * w as usize
                                + tile / tiles * stride * h as usize];
                            if v.iter().any(|x| !x.is_finite()) || (pos[3] == 0. && v != [0.; 4]) {
                                return Err("invalid material output".into());
                            }
                            let plane = if tiles == 2 {
                                [0, 1, 12, 14][tile]
                            } else {
                                tile
                            };
                            if pos[3] > 0.
                                && plane == 14
                                && (v[3] != 1. || v[0] != 0. || v[1] != out[pixels + idx][0])
                            {
                                return Err("material/instance mismatch".into());
                            }
                            if matches!(plane, 0 | 1 | 12 | 14) {
                                for x in v {
                                    digest =
                                        digest.wrapping_mul(16_777_619) ^ u64::from(x.to_bits());
                                }
                            }
                        }
                    }
                    if first_material.replace(digest).is_some_and(|d| d != digest) {
                        return Err("mismatching material records".into());
                    }
                    println!("material_hash={digest:016x}");
                }
                reference = Some(out);
                println!(
                    "{mode:?} n={count} tris={} fps={:.2} gpu={p50:.5} p95={p95:.5} p99={p99:.5} AS={:.3} mem={:.2} error={error:.9} hits={hits} hash={hash:016x} upload={}",
                    v.triangle_count(),
                    gpu.len() as f64 / wall,
                    v.acceleration_bytes().total() as f64 / 1_048_576.,
                    memory.report(),
                    v.stats().upload_bytes
                );
            }
        }
    }
    Ok(())
}
