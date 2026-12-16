//! Reproducible, serialized query frames. Arguments: instances, triangles
//! per prototype (a square), moving instances, width, optional cumulative stage.
//! Select tlas, ptlas or auto in argument 6 to isolate a layout per process.
//! For sparse and queue cases argument 7 sets the stride between active rays.
//! Use resident for GPU-authored transforms, full for all consumer stages
//! plus resident transforms or compact for packed attributes and core material.
//! `TILEINK_QUERY_CAPTURE` exports raw RGBA32F planes.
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
    let phase = std::env::args().nth(5).unwrap_or_default();
    let compact = phase == "compact";
    let resident = matches!(
        phase.as_str(),
        "cycle" | "dirty" | "resident" | "full" | "auto"
    ) || compact;
    if !matches!(
        phase.as_str(),
        "" | "compact"
            | "sparse"
            | "queue"
            | "core"
            | "packed"
            | "auto"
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
        if matches!(phase.as_str(), "sparse" | "queue") {
            let stride = arg(7, 16)?;
            if stride == 0 {
                return Err("ray stride cannot be zero".into());
            }
            for (i, ray) in data[(w * h) as usize..].iter_mut().enumerate() {
                if !i.is_multiple_of(stride) {
                    ray[2] = 0.;
                } else if (i / stride).is_multiple_of(2) {
                    ray[3] = 2.;
                }
            }
        }
        Some((
            GpuQueries::new(&dev, [w, h])?,
            dev.upload([w, 2 * h], &data)?,
        ))
    };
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
        Some("auto") => &[TlasMode::Auto],
        None => &[TlasMode::Standard, TlasMode::Partitioned],
        _ => return Err("expected tlas, ptlas or auto".into()),
    };
    for &mode in modes {
        if mode == TlasMode::Partitioned && !dev.supports_partitioned_queries() {
            if modes.len() == 1 {
                return Err("partitioned queries unavailable".into());
            }
            continue;
        }
        let mut cache = QueryCache::new(&dev);
        let cache_mode = if modes.len() > 1 && phase == "auto" && mode == TlasMode::Partitioned {
            TlasMode::Auto
        } else {
            mode
        };
        cache.policy.tlas.mode = cache_mode;
        let mut gpu = vec![];
        let mut wall = 0.;
        let mut peak = 0;
        if let Ok(s) = std::env::var("TILEINK_QUERY_BUILD_MIB") {
            cache.policy.tlas.auto_input_budget = s.parse::<u64>()? * 1_048_576;
        }
        let mut last = None;
        let mut transitions = Vec::new();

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
                if let Some(list) = &dirty {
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
            let prepare_ms = start.elapsed().as_secs_f64() * 1000.;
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
            if last == Some(TlasMode::Standard) && v.tlas_mode() == TlasMode::Partitioned {
                transitions.push((prepare_ms, t));
            }
            last = Some(v.tlas_mode());
            if i == 36
                && let Some((cpu, t)) = transitions.first()
            {
                println!(
                    "returns={} first_cpu={cpu:.5} first_gpu={t:.5}",
                    transitions.len()
                );
            }
            if cache_mode == TlasMode::Auto && i == 36 {
                println!(
                    "automatic={:?} feedback={:?}",
                    v.tlas_mode(),
                    v.motion_stats()
                );
            }
            if i >= 6 {
                wall += start.elapsed().as_secs_f64();
                gpu.push(t);
                if let Some((a, b)) = start_bytes.zip(ctx.memory_usage()) {
                    peak = peak.max(b.used_bytes.saturating_sub(a.used_bytes));
                }
            }
            if i == 36 {
                gpu.sort_by(f64::total_cmp);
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
                    for idx in 0..pixels {
                        if out[idx + 3 * pixels][3] == 1. {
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
                    println!("max_xy={max_motion:.8}");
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
