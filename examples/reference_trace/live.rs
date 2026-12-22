//! Measure the public viewport path. Include presentation conversion in GPU
//! timestamps but never include the PNG readback or shader warmup.
use super::*;
use std::{fmt::Write as _, path::Path, time::Instant};
use tileink::scene3d::{Renderer3D, View};

const PREFIX: usize = 12;
const PERIOD: usize = 120;

// One full cycle returns to the exported Blender pose. Use the same frame
// index for the timed run and replay, independent of host speed.
#[derive(Clone, Copy, PartialEq)]
enum Motion {
    Fixed,
    Camera,
    Light,
    Objects,
    Full,
}

impl Motion {
    fn pose(self, key: &Camera, frame: usize) -> (Camera, Mat4) {
        let tick = (frame % PERIOD + PERIOD - PREFIX) % PERIOD;
        let mut pose = Camera { ..*key };
        let mut transform = Mat4::IDENTITY;
        if self == Self::Fixed || tick == 0 {
            return (pose, transform);
        }
        let (s, c) = (std::f32::consts::TAU * tick as f32 / PERIOD as f32).sin_cos();
        let center = Vec3::from(key.target);
        if matches!(self, Self::Camera | Self::Full) {
            let offset = Vec3::from(key.eye) - center;
            let orbit = glam::Quat::from_rotation_z(0.09 * s);
            pose.eye = (center + orbit * offset * (1. - 0.025 * (1. - c))).into();
        }
        if matches!(self, Self::Light | Self::Full) {
            pose.environment_yaw += 0.35 * s;
            pose.key_light = Some(key.key_light.unwrap_or(1.) * (1. + 0.25 * s));
        }
        if matches!(self, Self::Objects | Self::Full) {
            transform = Mat4::from_translation(center)
                * Mat4::from_rotation_z(-0.12 * s)
                * Mat4::from_translation(-center);
        }
        (pose, transform)
    }
}

pub(super) fn run(
    ctx: &tileink::NativeContext,
    scene: &pbr::Scene<'_>,
    export: &Export,
    world: Option<&GpuEnvironment>,
    initial: Option<u64>,
    root: &Path,
) -> Result<()> {
    if let Ok(list) = env::var("TRACE_SWEEP") {
        // An independent viewport per budget keeps the frame address and
        // residency comparable. Reuse only the immutable asset uploads.
        let budgets: Vec<u32> = list
            .split(',')
            .map(str::parse)
            .collect::<std::result::Result<_, _>>()?;
        for samples in budgets {
            run_budget(
                ctx,
                scene,
                export,
                world,
                initial,
                &root.join(samples.to_string()),
                Some(samples),
            )?;
        }
        return Ok(());
    }
    run_budget(ctx, scene, export, world, initial, root, None)
}

fn run_budget(
    ctx: &tileink::NativeContext,
    scene: &pbr::Scene<'_>,
    export: &Export,
    world: Option<&GpuEnvironment>,
    initial: Option<u64>,
    root: &Path,
    budget: Option<u32>,
) -> Result<()> {
    let samples = match budget {
        Some(value) => value,
        None => env::var("TRACE_SPP")
            .unwrap_or_else(|_| "1".into())
            .parse()?,
    };
    let frames: usize = env::var("TRACE_FRAMES")
        .unwrap_or_else(|_| "120".into())
        .parse()?;
    let n = export.cameras.len();
    if frames == 0 || n == 0 {
        return Err("missing frames or cameras".into());
    }
    let motion = match env::var("TRACE_MOTION").as_deref() {
        Err(_) | Ok("fixed") => Motion::Fixed,
        Ok("camera") => Motion::Camera,
        Ok("light") => Motion::Light,
        Ok("objects") => Motion::Objects,
        Ok("full") => Motion::Full,
        _ => return Err("invalid TRACE_MOTION".into()),
    };
    if motion != Motion::Fixed && n != 1 {
        return Err("procedural motion requires one exported camera".into());
    }
    let sweep = budget.is_some();
    if sweep && (motion != Motion::Fixed || n != 1) {
        return Err("TRACE_SWEEP requires one static camera".into());
    }
    let warmup = if sweep { 1 } else { PREFIX };
    let group = env::var("TRACE_MOVE_PREFIX").unwrap_or_default();
    let moving: Vec<_> = export
        .meshes
        .iter()
        .enumerate()
        .filter_map(|(i, m)| (m.name.starts_with(&group) && m.emission == [0.; 3]).then_some(i))
        .collect();
    if matches!(motion, Motion::Full | Motion::Objects) && moving.is_empty() {
        return Err("no movable instances match TRACE_MOVE_PREFIX".into());
    }
    let mut instances: Vec<_> = scene
        .instances
        .iter()
        .map(|i| pbr::Instance { ..*i })
        .collect();

    let cache = bench::cache()?;
    let settings = pbr::RaySettings {
        samples,
        bounces: export.bounces,
        schedule: match env::var("TRACE_SCHEDULE").as_deref() {
            Ok("local") => PathSchedule::Local,
            Err(_) | Ok("mega" | "") => PathSchedule::Megakernel,
            _ => return Err("invalid live TRACE_SCHEDULE".into()),
        },
        restir_pt: match env::var("TRACE_RESTIR_PT").as_deref() {
            Err(_) | Ok("0") => None,
            Ok("1") => Some(pbr::RestirPtEnhanced {
                max_history: env::var("TRACE_RESTIR_HISTORY")
                    .ok()
                    .map(|v| v.parse())
                    .transpose()?
                    .unwrap_or_else(|| pbr::RestirPtEnhanced::default().max_history),
                spatial_reuse: match env::var("TRACE_RESTIR_SPATIAL").as_deref() {
                    Err(_) | Ok("1") => true,
                    Ok("0") => false,
                    _ => return Err("invalid TRACE_RESTIR_SPATIAL".into()),
                },
            }),
            _ => return Err("invalid TRACE_RESTIR_PT".into()),
        },
        path_roulette: match env::var("TRACE_ROULETTE").as_deref() {
            Ok("1") => true,
            Err(_) | Ok("0") => false,
            _ => return Err("invalid TRACE_ROULETTE".into()),
        },
        roulette_threshold: env::var("TRACE_ROULETTE_THRESHOLD")
            .ok()
            .map(|v| v.parse::<f32>())
            .transpose()?
            .unwrap_or(pbr::RaySettings::DEFAULT_ROULETTE_THRESHOLD),
        environment: export.sky,
        mode: match env::var("TRACE_MODE").as_deref() {
            Ok("hybrid") => TransportMode::Hybrid,
            Err(_) | Ok("path") => TransportMode::Path,
            _ => return Err("invalid TRACE_MODE".into()),
        },
        direct_lighting: match env::var("TRACE_DIRECT").as_deref() {
            Ok("deferred") => pbr::DirectLighting::Deferred,
            Err(_) | Ok("integrated") => pbr::DirectLighting::Integrated,
            _ => return Err("invalid TRACE_DIRECT".into()),
        },
        indirect_denoise: env::var("TRACE_INDIRECT_DENOISE")
            .ok()
            .map(|json| serde_json::from_str(&json))
            .transpose()?
            .unwrap_or_default(),
        path_guiding: env::var("TRACE_GUIDING").as_deref() == Ok("on"),
        cache,
        filter: match env::var("TRACE_FX").as_deref() {
            Ok("rr") => Some(RayFilter::RayReconstruction(RayModel::Default)),
            Ok("rr-f") => Some(RayFilter::RayReconstruction(RayModel::F)),
            Ok("relax") => Some(RayFilter::Relax),
            Ok("reblur") => Some(RayFilter::Reblur),
            Err(_) | Ok("off") => None,
            _ => return Err("invalid TRACE_FX".into()),
        },
        ..Default::default()
    };
    // Optional point-light rig in world coordinates. Keep the stock
    // Blender/Cycles inputs untouched for the regular viewport sweep.
    let points: Vec<[[f32; 3]; 2]> = env::var("TRACE_POINTS")
        .ok()
        .map(|json| serde_json::from_str(&json))
        .transpose()?
        .unwrap_or_default();
    let mut lamps: Vec<_> = points
        .into_iter()
        .map(|[position, intensity]| Light::new(LightKind::Point { position }, intensity))
        .collect();
    // Position, direction, RGB intensity and cone half angles in radians.
    type Spot = ([f32; 3], [f32; 3], [f32; 3], [f32; 2]);
    let spots: Vec<Spot> = env::var("TRACE_SPOTS")
        .ok()
        .map(|json| serde_json::from_str(&json))
        .transpose()?
        .unwrap_or_default();
    lamps.extend(spots.into_iter().map(
        |(position, direction, intensity, [inner_angle, outer_angle])| {
            Light::new(
                LightKind::Spot {
                    position,
                    direction,
                    inner_angle,
                    outer_angle,
                },
                intensity,
            )
        },
    ));
    let size = [export.width, export.height];
    let target = ctx.create_texture(size[0], size[1])?;

    let aspect = size[0] as f32 / size[1] as f32;
    let vertical_fov = 2. * (export.sensor / (2. * export.lens * aspect)).atan();
    let mut times = Vec::new();
    let mut wall = 0.;
    let capture = sweep || env::var_os("TRACE_LINEAR").is_some();
    // Validate a full motion cycle without retaining 120 full-size RGB dumps.
    let check_cycle =
        capture && motion != Motion::Fixed && env::var_os("TRACE_CHECK_CYCLE").is_some();
    if check_cycle && frames < PERIOD {
        return Err("TRACE_CHECK_CYCLE requires at least 120 measured frames".into());
    }
    let mut passes = std::collections::BTreeMap::new();
    let mut initial_passes = Vec::new();
    let mut peak = 0;
    let backend = if cfg!(feature = "dx12") {
        "dx12"
    } else {
        "vulkan"
    };
    fs::create_dir_all(root)?;
    let mut materials = scene.materials.to_vec();
    for (m, mesh) in materials.iter_mut().zip(&export.meshes) {
        m.double_sided = mesh.emission != [0.; 3];
    }
    let png = !capture && env::var_os("TRACE_TIMINGS_ONLY").is_none();
    let mut timeline = Vec::new();
    let mut invalid_pixels = 0;
    let start = Instant::now();
    let mut draw = |renderer: &mut Renderer3D, j: usize, phase: &'static str| -> Result<()> {
        let measured = phase == "measure";
        let k = j % (2 * n);
        let key = &export.cameras[k.min(2 * n - 1 - k)];
        let now = Instant::now();
        let (key, model) = motion.pose(key, j);
        if matches!(motion, Motion::Full | Motion::Objects) {
            for &i in &moving {
                instances[i].model = model * scene.instances[i].model;
            }
        }
        if let Some(env) = world {
            renderer.set_ray_environment(Some(key.world(env)?))?;
        }
        for ((m, base), mesh) in materials
            .iter_mut()
            .zip(scene.materials)
            .zip(&export.meshes)
        {
            if mesh.name == "Softbox" {
                m.emissive_strength = base.emissive_strength * key.key_light.unwrap_or(1.);
            }
        }
        let view = View {
            camera: glam::camera::rh::view::look_at_mat4(
                key.eye.into(),
                key.target.into(),
                Vec3::Z,
            ),
            vertical_fov,
            near: 0.01,
            far: 100.,
        };
        let current = pbr::Scene {
            materials: &materials,
            instances: &instances,
            ..*scene
        };
        let mut ms = 0.;
        let mut lighting = 0.;
        for job in current
            .render_rays(renderer, &target, size, view, settings, &lamps)?
            .submissions
        {
            let name = job.pass_info().map_or("Other", |info| info.0);
            if capture && phase == "prefix" && j == 0 {
                initial_passes.push(name);
            }
            let duration = bench::elapsed(job)?;
            if matches!(name, "Hybrid lighting" | "Ray transport") {
                lighting += duration;
            }
            if measured {
                *passes.entry(name).or_insert(0.) += duration;
            }
            ms += duration;
        }
        let elapsed = now.elapsed().as_secs_f64();
        if phase == "prefix" && j == 0 {
            println!(
                "transport schedule {:?}",
                renderer.ray_schedule().ok_or("missing schedule")?
            );
        }
        timeline.push((
            phase,
            j,
            now.duration_since(start).as_secs_f64(),
            elapsed,
            ms,
            lighting,
        ));
        if measured {
            wall += elapsed;
            times.push(ms);
            peak = peak.max(
                ctx.memory_usage()
                    .ok_or("missing memory telemetry")?
                    .used_bytes,
            );
        }
        // Static convergence runs read only the last completed frame,
        // after all timed work. Motion capture uses the separate replay.
        if (phase == "capture" && j >= warmup) || (sweep && measured && j == warmup + frames - 1) {
            let keep = motion == Motion::Fixed || (j - warmup).is_multiple_of(PERIOD / 4);
            if !keep && !check_cycle {
                return Ok(());
            }
            if capture {
                let source = renderer.ray_output().ok_or("missing linear output")?;
                let pixels = SamplingDevice::new(ctx).read_f32(source)?;
                for (index, pixel) in pixels.iter().enumerate() {
                    if pixel[3] != 1. || !pixel.iter().all(|v| v.is_finite()) {
                        if invalid_pixels < 8 {
                            let width = size[0] as usize;
                            eprintln!(
                                "invalid radiance on replay frame {} at ({}, {}): {pixel:?}",
                                j - warmup,
                                index % width,
                                index / width
                            );
                        }
                        invalid_pixels += 1;
                    }
                }
                if !keep {
                    return Ok(());
                }
                let rgb: Vec<_> = pixels
                    .iter()
                    .flat_map(|p| p[..3].iter().flat_map(|x| x.to_le_bytes()))
                    .collect();
                fs::write(
                    root.join(format!("{backend}-{samples}-{}.rgb", j - warmup)),
                    rgb,
                )?;
            } else if png {
                target
                    .readback()?
                    .readback()?
                    .save(root.join(format!("{backend}-{}.png", j - warmup)))?;
            }
        }
        Ok(())
    };

    {
        let mut renderer = Renderer3D::new(ctx);
        for j in 0..warmup {
            draw(&mut renderer, j, "prefix")?;
        }
        for j in warmup..warmup + frames {
            draw(&mut renderer, j, "measure")?;
        }
    }
    // Replay the identical prefix on a fresh renderer after measurement.
    // No readback, disk IO or additional warmup alters the timed stream.
    if !capture {
        target
            .readback()?
            .readback()?
            .save(root.join(format!("{backend}.png")))?;
    }
    if !sweep && (capture || png) {
        let mut replay = Renderer3D::new(ctx);
        let replay_frames = if motion == Motion::Fixed {
            n
        } else if check_cycle {
            PERIOD
        } else {
            PERIOD * 3 / 4 + 1
        };
        for j in 0..warmup + frames.min(replay_frames) {
            draw(&mut replay, j, "capture")?;
        }
    }
    let mut report = String::from("phase,frame,start_ms,wall_ms,gpu_ms,lighting_ms\n");
    for (phase, j, start_s, wall_s, gpu_ms, lighting_ms) in timeline {
        writeln!(
            report,
            "{phase},{j},{:.6},{:.6},{gpu_ms:.6},{lighting_ms:.6}",
            start_s * 1000.,
            wall_s * 1000.
        )?;
    }
    fs::write(root.join(format!("{backend}-{samples}-frames.csv")), report)?;
    times.sort_by(f64::total_cmp);
    let q = |p: usize| times[(frames * p).div_ceil(100) - 1];
    fs::write(
        root.join(format!("{backend}.csv")),
        format!(
            "spp,frames,fps,median,p95,p99,peak_bytes,initial_bytes\n{samples},{frames},{:.3},{:.6},{:.6},{:.6},{peak},{}\n",
            frames as f64 / wall,
            q(50),
            q(95),
            q(99),
            initial.ok_or("missing initial usage")?
        ),
    )?;
    if capture {
        fs::write(
            root.join(format!("{backend}-{samples}-initial.txt")),
            initial_passes.join("\n"),
        )?;
        let mut report = String::from("pass,mean_ms\n");
        for (name, duration) in passes {
            writeln!(report, "{name},{:.6}", duration / frames as f64)?;
        }
        fs::write(root.join(format!("{backend}-{samples}-passes.csv")), report)?;
    }
    if invalid_pixels != 0 {
        return Err(format!("invalid viewport radiance in {invalid_pixels} samples").into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn motion_replays_the_export_and_isolates_each_change() {
        let key = Camera {
            eye: [3., -4., 1.],
            target: [1., 2., 0.25],
            environment_yaw: 0.25,
            key_light: Some(2.),
        };
        for frame in [PREFIX, PREFIX + PERIOD, PREFIX + 2 * PERIOD] {
            let (pose, model) = Motion::Full.pose(&key, frame);
            assert_eq!(pose.eye, key.eye);
            assert_eq!(pose.target, key.target);
            assert_eq!(pose.environment_yaw, key.environment_yaw);
            assert_eq!(pose.key_light, key.key_light);
            assert_eq!(model, Mat4::IDENTITY);
        }
        for tick in [0, PREFIX + PERIOD / 4, PREFIX + PERIOD * 3 / 4] {
            let (full, model) = Motion::Full.pose(&key, tick);
            assert_ne!(full.eye, key.eye);
            assert_ne!(full.key_light, key.key_light);
            assert_ne!(full.environment_yaw, key.environment_yaw);
            assert_ne!(model, Mat4::IDENTITY);
            let pivot = Vec3::from(key.target);
            assert!((model.transform_point3(pivot) - pivot).length() < 1e-6);
            for mode in [
                Motion::Camera,
                Motion::Objects,
                Motion::Light,
                Motion::Fixed,
            ] {
                let (camera, transform) = mode.pose(&key, tick);
                assert_eq!(
                    camera.eye,
                    if mode == Motion::Camera {
                        full.eye
                    } else {
                        key.eye
                    }
                );
                let light = if mode == Motion::Light { &full } else { &key };
                assert_eq!(camera.environment_yaw, light.environment_yaw);
                assert_eq!(camera.key_light, light.key_light);
                assert_eq!(
                    transform,
                    if mode == Motion::Objects {
                        model
                    } else {
                        Mat4::IDENTITY
                    }
                );
            }
        }
    }
}
