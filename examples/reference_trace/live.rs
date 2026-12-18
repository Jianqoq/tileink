//! Measure the public viewport path. Include presentation conversion in GPU
//! timestamps but never include the PNG readback or shader warmup.
use super::*;
use std::{fmt::Write as _, path::Path, time::Instant};
use tileink::scene3d::{Renderer3D, View};

pub(super) fn run(
    ctx: &tileink::NativeContext,
    scene: &pbr::Scene<'_>,
    export: &Export,
    world: Option<&GpuEnvironment>,
    initial: Option<u64>,
    root: &Path,
) -> Result<()> {
    let samples = env::var("TRACE_SPP")
        .unwrap_or_else(|_| "1".into())
        .parse()?;
    let frames: usize = env::var("TRACE_FRAMES")
        .unwrap_or_else(|_| "120".into())
        .parse()?;
    let n = export.cameras.len();
    if frames == 0 || n == 0 {
        return Err("missing frames or cameras".into());
    }

    let settings = pbr::RaySettings {
        samples,
        bounces: export.bounces,
        path_roulette: match env::var("TRACE_ROULETTE").as_deref() {
            Ok("1") => true,
            Err(_) | Ok("0") => false,
            _ => return Err("invalid TRACE_ROULETTE".into()),
        },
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
        reuse: bench::reuse()?,
        cache: match env::var("TRACE_CACHE").as_deref() {
            Ok("nrc") => RadianceCache::Nrc { extent: 2. },
            Ok("sharc") => RadianceCache::Sharc,
            Err(_) | Ok("off") => RadianceCache::Native,
            _ => return Err("invalid TRACE_CACHE".into()),
        },
        filter: match env::var("TRACE_FX").as_deref() {
            Ok("rr") => Some(RayFilter::RayReconstruction(RayModel::Default)),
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
    let mut renderer = Renderer3D::new(ctx);
    let size = [export.width, export.height];
    let target = ctx.create_texture(size[0], size[1])?;

    let aspect = size[0] as f32 / size[1] as f32;
    let vertical_fov = 2. * (export.sensor / (2. * export.lens * aspect)).atan();
    let mut times = Vec::new();
    let mut wall = 0.;
    let capture = env::var_os("TRACE_LINEAR").is_some();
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
    for j in 0..frames + 12 {
        let k = j % (2 * n);
        let key = &export.cameras[k.min(2 * n - 1 - k)];
        let now = Instant::now();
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
            ..*scene
        };
        let mut ms = 0.;
        for job in current
            .render_rays(&mut renderer, &target, size, view, settings, &lamps)?
            .submissions
        {
            let name = job.pass_info().map_or("Other", |info| info.0);
            if capture && j == 0 {
                initial_passes.push(name);
            }
            let duration = bench::elapsed(job)?;
            if j >= 12 {
                *passes.entry(name).or_insert(0.) += duration;
            }
            ms += duration;
        }
        if j >= 12 {
            wall += now.elapsed().as_secs_f64();
            times.push(ms);
            peak = peak.max(
                ctx.memory_usage()
                    .ok_or("missing memory telemetry")?
                    .used_bytes,
            );
            if capture && j < 12 + n {
                let source = renderer.ray_output().ok_or("missing linear output")?;
                let pixels = SamplingDevice::new(ctx).read_f32(source)?;
                if pixels
                    .iter()
                    .any(|p| p[3] != 1. || !p.iter().all(|v| v.is_finite()))
                {
                    return Err("invalid viewport radiance".into());
                }
                let rgb: Vec<_> = pixels
                    .iter()
                    .flat_map(|p| p[..3].iter().flat_map(|x| x.to_le_bytes()))
                    .collect();
                fs::write(
                    root.join(format!("{backend}-{samples}-{}.rgb", j - 12)),
                    rgb,
                )?;
            } else if env::var_os("TRACE_TIMINGS_ONLY").is_none() && j < 12 + n {
                target
                    .readback()?
                    .readback()?
                    .save(root.join(format!("{backend}-{}.png", j - 12)))?;
            }
        }
    }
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
        return Ok(());
    }
    target
        .readback()?
        .readback()?
        .save(root.join(format!("{backend}.png")))?;
    Ok(())
}
