//! Measure the public viewport path. Include presentation conversion in GPU
//! timestamps but never include the PNG readback or shader warmup.
use super::*;
use std::{path::Path, time::Instant};
use tileink::scene3d::{Renderer3D, View};

pub(super) fn run(
    ctx: &tileink::NativeContext,
    scene: &pbr::Scene<'_>,
    export: &Export,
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
        environment: export.sky,
        mode: match env::var("TRACE_MODE").as_deref() {
            Ok("hybrid") => TransportMode::Hybrid,
            Err(_) | Ok("path") => TransportMode::Path,
            _ => return Err("invalid TRACE_MODE".into()),
        },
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
    let mut renderer = Renderer3D::new(ctx);
    let size = [export.width, export.height];
    let target = ctx.create_texture(size[0], size[1])?;

    let aspect = size[0] as f32 / size[1] as f32;
    let vertical_fov = 2. * (export.sensor / (2. * export.lens * aspect)).atan();
    let mut times = Vec::new();
    let mut wall = 0.;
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
            .render_rays(&mut renderer, &target, size, view, settings, &[])?
            .submissions
        {
            ms += bench::elapsed(job)?;
        }
        if j >= 12 {
            wall += now.elapsed().as_secs_f64();
            times.push(ms);
            peak = peak.max(
                ctx.memory_usage()
                    .ok_or("missing memory telemetry")?
                    .used_bytes,
            );
            if env::var_os("TRACE_TIMINGS_ONLY").is_none() && j < 12 + n {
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
    target
        .readback()?
        .readback()?
        .save(root.join(format!("{backend}.png")))?;
    Ok(())
}
