//! Mixed residency test. One million independently placed plants share a
//! wind-deformed mesh. A separate articulated rig crosses a fast moving view.
//! The default run samples a single plane behind the camera. Pass `mixed`
//! to test eight overlapping targets, mapped materials and visibility.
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
use tileink::scene3d::{
    deform::{self, Deformer, Influence, Pose},
    sampling::{
        SamplingDevice,
        restir::{Settings, Strategy},
        scene::*,
    },
    *,
};
#[cfg(tileink_native_runtime)]
const N: usize = 1_000_000;

#[cfg(tileink_native_runtime)]
fn rig() -> (Vec<Vertex>, Vec<u32>, Vec<Influence>) {
    let mut vertices = vec![];
    let mut indices = vec![];
    let mut joints = vec![];
    for (i, (x, y, w, h, bone)) in [
        (0., 0., 0.09, 0.14, 0),
        (0., 0.22, 0.06, 0.06, 0),
        (-0.15, 0., 0.03, 0.13, 1),
        (0.15, 0., 0.03, 0.13, 2),
        (-0.05, -0.28, 0.028, 0.135, 2),
        (0.05, -0.28, 0.028, 0.135, 1),
    ]
    .into_iter()
    .enumerate()
    {
        for [dx, dy] in [[-w, -h], [w, -h], [w, h], [-w, h]] {
            vertices.push(Vertex {
                position: [x + dx, y + dy, 0.],
                normal: [0., 0., 1.],
                uv: [0.; 2],
            });
            joints.push(Influence {
                joints: [bone, 0, 0, 0],
                weights: [1., 0., 0., 0.],
            });
        }
        indices.extend([0, 1, 2, 2, 3, 0].map(|v| v + 4 * i as u32));
    }
    (vertices, indices, joints)
}

#[cfg(tileink_native_runtime)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut ctx = graphics::context()?;
    ctx.set_gpu_timing(true)?;
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    let report = std::env::var_os("TILEINK_QUERY_PROFILE");
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    ctx.set_pass_profiling(report.is_some())?;
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    let mut captures = Vec::new();
    let mem = ctx.memory_usage();
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    let track =
        std::env::var_os("TILEINK_QUERY_ALLOCATIONS").map(|path| (path, ctx.track_allocations()));
    // Keep diagnostic heap observations opt-in. They can perturb frame time.
    let point = |stage: &str| {
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        if let Some((_, tracker)) = &track
            && let Some((a, b)) = mem.zip(ctx.memory_usage())
        {
            let s = tracker.snapshot();
            println!(
                "allocation_stage={stage} driver_delta={} owned={} high={} untracked={}",
                i128::from(b.used_bytes) - i128::from(a.used_bytes),
                s.local_bytes,
                s.peak_local_bytes,
                s.untracked
            );
        }
        #[cfg(feature = "metal")]
        let _ = stage;
    };
    let d = SamplingDevice::new(&ctx);
    let mode = match std::env::args().nth(1).as_deref() {
        Some("ptlas") => TlasMode::Partitioned,
        Some("tlas") | None => TlasMode::Standard,
        _ => return Err("expected tlas or ptlas".into()),
    };
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    let capture = std::env::var_os("TILEINK_QUERY_PIPELINE_RECORD");
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    if capture.is_some() {
        ctx.begin_pipeline_capture()?;
    }
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    let warmup = std::env::var_os("TILEINK_QUERY_PIPELINE_MANIFEST");
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    let demand = std::env::var_os("TILEINK_QUERY_ON_DEMAND").is_some();
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    if let Some(path) = &warmup {
        let order = std::env::var("TILEINK_QUERY_PRIORITY").unwrap_or_default();
        let first = order
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>();
        let count = ctx.start_pipeline_warmup_prioritized(&std::fs::read(path)?, &first)?;
        println!("precompile={count}");
    }
    let (trees, tri, skin, deltas) = foliage::build();
    let forest = Mesh::new(&ctx, &trees, &tri)?;
    let (wind, upload) = Deformer::upload(
        &ctx,
        &trees,
        &vec![pbr::Attributes::default(); trees.len()],
        &skin,
        &deltas,
    )?;
    upload.wait()?;
    let leaves = wind.stream()?;
    let plants = LodChain::new(&forest).with_stream(&leaves, None)?;
    let (body, faces, joints) = rig();
    let actor = Mesh::new(&ctx, &body, &faces)?;
    let (skeleton, upload) = Deformer::upload(
        &ctx,
        &body,
        &vec![pbr::Attributes::default(); body.len()],
        &joints,
        &[],
    )?;
    upload.wait()?;
    let pose = skeleton.stream()?;
    let character = LodChain::new(&actor).with_stream(&pose, None)?;
    let plane = Mesh::new(
        &ctx,
        &[[-3., -3.], [3., -3.], [3., 3.], [-3., 3.]].map(|[x, y]| Vertex {
            position: [x, y, 0.],
            normal: [0., 0., 1.],
            uv: [0.; 2],
        }),
        &[0, 1, 2, 2, 3, 0],
    )?;
    let endpoint = LodChain::new(&plane);
    let tex = ctx.create_texture(1, 1)?;
    let mut scene = Scene3D::new(&ctx);
    // Supply "transforms" to replay the same animation with full input.
    let mut full = false;
    let mut periodic = false;
    let mut mixed = false;
    let mut fixed = false;
    let mut pressure = false;
    let mut sparse = false;
    let mut size = [1920_u32, 1080];
    for option in std::env::args().skip(2) {
        match option.as_str() {
            "transforms" => full = true,
            "periodic" => periodic = true,
            "mixed" => mixed = true,
            "fixed" => fixed = true,
            "pressure" => pressure = true,
            "sparse" => sparse = true,
            "720p" => size = [1280, 720],
            "1440p" => size = [2560, 1440],
            "4k" => size = [3840, 2160],
            _ => {
                return Err(
                    "expected transforms, mixed, periodic, sparse, fixed, pressure, 720p, 1440p or 4k"
                        .into(),
                );
            }
        }
    }
    if fixed && pressure {
        return Err("choose either pressure or fixed".into());
    }
    let zoom = if sparse { 0.25 } else { 1. };
    let [width, height] = size.map(|v| v as f32 * zoom);
    // The mixed run covers multiple selectable owners, overlapping
    // occluders outside the primary frustum and mapped material reads.
    let count = N + 1 + if mixed { 8 } else { 1 };
    let stride = count.div_ceil(1024) * 1024;
    let mut rows = full.then(|| vec![[0.; 4]; 3 * stride]);
    for i in 0..count {
        let (geometry, model) = match i {
            N => (&character, Mat4::from_translation(Vec3::Z * 0.25)),
            i if i > N => {
                let index = (i - N - 1) as f32;
                (
                    &endpoint,
                    Mat4::from_translation(Vec3::new(index * 0.6, 0., -1. - 0.25 * index)),
                )
            }
            _ => {
                let center = Vec3::new((i % 1000) as f32 + 0.5, (i / 1000) as f32 + 0.5, 0.)
                    * 0.002
                    - Vec3::new(1., 1., -0.5);
                (
                    &plants,
                    Mat4::from_translation(center) * Mat4::from_scale(Vec3::splat(0.002)),
                )
            }
        };
        scene.set(
            i as u64,
            SceneInstance {
                geometry,
                model,
                albedo: &tex,
                tint: [1.; 4],
            },
        )?;
        if let Some(rows) = &mut rows {
            for j in 0..3 {
                rows[i + j * stride] = model.row(j).to_array();
            }
        }
    }
    point("assets");
    let transforms = rows
        .map(|rows| d.upload([1024, (stride / 1024 * 3) as u32], &rows))
        .transpose()?;
    point("transforms");
    let mut cache = QueryCache::new(&d);
    cache.policy.tlas.mode = mode;
    // Vegetation sway and joint motion repeat locally. The instance grid
    // never migrates. Keep regular BLAS rebuilds, avoid re-sorting this grid.
    if !periodic {
        cache.policy.pose_top_refits = Some(u32::MAX);
    }

    let mut vis = GpuVisibility::new(&d, size)?;
    vis.set_packed_surfaces(true)?;
    if mixed {
        let (atlas, upload) = pbr::Atlas::upload(&ctx, [([1, 1], &[128u8, 64, 255, 255][..])])?;
        upload.wait()?;
        let map = pbr::Map {
            image: 0,
            uv: 0,
            address: [AddressMode::Repeat; 2],
            nearest: false,
            minification: pbr::Minification::default(),
            offset: [-1., 0.],
            scale: [1.; 2],
            rotation: 0.,
        };
        let mut material = pbr::Material {
            metallic: 0.4,
            roughness: 0.5,
            ..Default::default()
        };
        material.maps[0] = Some(map);
        material.maps[1] = Some(map);
        vis.request_materials(&atlas, &[material], MaterialOutput::Core, None)?;
    }
    let mut sampler = GpuSceneSampler::with_visibility(vis, Settings::new(Strategy::Direct), 1)?;
    // Keep the same feedback pass for deterministic comparisons, but lock
    // its lower and upper bounds so timestamps cannot change replay keys.
    sampler.adaptive_budget(Some((
        if fixed { 2 } else { 1 },
        if pressure { 1.6 } else { 6. },
    )))?;
    sampler.prewarm_transforms(if full {
        TransformStream::Local
    } else {
        TransformStream::Poses
    });
    let mut times = vec![];
    let trace = std::env::var_os("TILEINK_QUERY_TRACE").is_some();
    let mut costs = Vec::new();
    let mut memory = timing::Memory::default();
    let mut wall = 0.;
    let last_frame = timing::last()? as u32;
    point("surfaces");
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    if let Some(progress) = ctx.pipeline_warmup_progress() {
        println!("warmup_at_boundary={progress:?}");
    }
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    if warmup.is_some() && !demand {
        let boundary = std::time::Instant::now();
        let installed = ctx.finish_pipeline_warmup()?;
        println!(
            "precompile_at_boundary={installed} wait_us={}",
            boundary.elapsed().as_micros()
        );
    }
    point("compiled");
    let start_clock = std::time::Instant::now();
    for frame in 0..=last_frame {
        let start = std::time::Instant::now();
        let swing = if frame % 2 == 0 { 1. } else { -1. };
        let foliage_pose = Pose {
            joints: vec![
                Mat4::IDENTITY,
                Mat4::from_translation(Vec3::X * (swing * 0.04)),
            ],
            inverse_bind: vec![Mat4::IDENTITY; 2],
            inverse_mesh: Mat4::IDENTITY,
            weights: vec![swing],
        };
        let shift = Vec3::X * (swing * 0.01);
        let actor_pose = Pose {
            joints: vec![
                Mat4::IDENTITY,
                Mat4::from_translation(shift),
                Mat4::from_translation(-shift),
            ],
            inverse_bind: vec![Mat4::IDENTITY; 3],
            inverse_mesh: Mat4::IDENTITY,
            weights: vec![],
        };
        // Both palettes and both deformations can run side by side. The
        // scene build must still observe the two completed vertex streams.
        let poses = deform::evaluate_batch(&[
            deform::Binding {
                deformer: &wind,
                pose: &foliage_pose,
                output: &leaves,
            },
            deform::Binding {
                deformer: &skeleton,
                pose: &actor_pose,
                output: &pose,
            },
        ])?;
        let v = if frame == 0 {
            scene.queries(&mut cache, |i| QueryFlags {
                mask: 1,
                endpoints: i > N as u64,
            })?
        } else if let Some(t) = &transforms {
            cache.gpu_transforms(t)?
        } else {
            cache.gpu_poses()?
        };
        if frame == 0 {
            point("structure");
        }
        let x = [0., -0.25, 0., 0.25][frame as usize % 4];
        let job = sampler.run(
            v,
            CameraFrame {
                number: frame,
                generation: 0,
                view_projection: Mat4::from_translation(Vec3::X * (x * zoom))
                    * Mat4::from_scale(Vec3::new(zoom, zoom, 1.)),
                draws: 2,
                candidates: if mixed { 8 } else { 1 },
                allocation: None,
            },
        )?;
        let mut ms = 0.;
        let mut pose_ms = 0.;
        for (index, j) in [poses, job].into_iter().enumerate() {
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            let elapsed = if report.is_some() {
                let profile = j.wait_with_gpu_profile()?.ok_or("missing GPU profile")?;
                let elapsed = profile.elapsed;
                if matches!(frame, 0 | 6) {
                    captures.push((
                        frame,
                        if index == 0 { "poses" } else { "sampling" },
                        profile,
                    ));
                }
                elapsed
            } else {
                j.wait_with_gpu_time()?.ok_or("missing timestamps")?
            };
            #[cfg(not(any(feature = "dx12", feature = "vulkan")))]
            let elapsed = j.wait_with_gpu_time()?.ok_or("missing timestamps")?;
            ms += elapsed.as_secs_f64() * 1000.;
            if index == 0 {
                pose_ms = ms;
            }
        }
        if frame == 0 {
            point("first");
        } else if frame == 6 {
            point("running");
        }
        if trace {
            costs.push((
                frame,
                pose_ms,
                ms - pose_ms,
                v.stats().update,
                v.tlas_mode(),
                start_clock.elapsed().as_micros(),
                // Match completion to external clock or power telemetry.
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)?
                    .as_millis(),
            ));
            if matches!(frame, 0 | 6) {
                println!("frame={frame} {:?}", v.acceleration_bytes());
            }
        }
        if frame >= timing::WARMUP as u32 {
            wall += start.elapsed().as_secs_f64();
            times.push(ms);
            if let Some((a, b)) = mem.zip(ctx.memory_usage()) {
                memory.observe(a.used_bytes, b.used_bytes);
            }
        }
    }
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    if let Some(path) = report {
        std::fs::write(path, serde_json::to_vec_pretty(&captures)?)?;
    }
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    if warmup.is_some() && demand {
        println!(
            "warmup_at_exit={:?} installed_on_finish={}",
            ctx.pipeline_warmup_progress(),
            ctx.finish_pipeline_warmup()?
        );
    }
    point("steady");
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    if let Some((path, tracker)) = track {
        std::fs::write(path, serde_json::to_vec_pretty(&tracker.snapshot())?)?;
    }
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    if let Some(path) = capture {
        std::fs::write(path, ctx.finish_pipeline_capture()?)?;
    }
    for (frame, pose, query, update, layout, elapsed, completed) in costs {
        println!(
            "frame={frame} pose={pose:.6} query={query:.6} update={update:?} layout={layout:?} completed_ms={completed} elapsed_us={elapsed}"
        );
    }
    let [p50, p95, p99] = timing::percentiles(&mut times);
    let out = d.read_f32(sampler.receivers().ok_or("missing primary")?)?;
    let estimates = sampler.read()?;
    let (mut trees, mut body, mut hash) = (0, 0, 0u64);
    let mut err = 0f32;
    let mut velocity = 0f32;
    // Receiver IDs alone cannot detect changes to replay, weighting or
    // budget selection. Read after the timed interval on every backend.
    let pixels = estimates.len();
    let mut digest = 0u64;
    let mut selected = 0usize;
    for s in &estimates {
        if !s.weight.is_finite()
            || !s.confidence.is_finite()
            || !s.rgb.iter().all(|v| v.is_finite() && *v >= 0.)
        {
            return Err("invalid estimator".into());
        }
        selected += usize::from(s.key.is_some());
        for word in [
            u32::from(s.key.is_some()),
            s.key.unwrap_or_default(),
            s.age,
            s.origin,
            s.weight.to_bits(),
            s.confidence.to_bits(),
            s.duplication.to_bits(),
        ]
        .into_iter()
        .chain(s.rgb.map(f32::to_bits))
        {
            digest = digest.wrapping_mul(16_777_619) ^ u64::from(word);
        }
    }
    let budget = d.read_f32(sampler.allocation().ok_or("missing allocation")?)?;
    let draws = budget.iter().map(|s| s[0] as u64).sum::<u64>();
    if fixed && draws != 2 * pixels as u64 {
        return Err("fixed draw count changed".into());
    }
    if fixed || full || periodic {
        println!("policy fixed={fixed} transforms={full} periodic={periodic}");
    }
    println!(
        "extent={}x{} mixed={mixed} sparse={sparse} pressure={pressure} estimates={digest:016x} selected={selected} draws={draws}",
        size[0], size[1]
    );
    if mixed {
        let image = sampler
            .visibility()
            .materials()
            .ok_or("missing mapped materials")?;
        let values = d.read_f32(image)?;
        let w = size[0] as usize;
        let mut visible = 0;
        let mut blocked = 0;
        for (i, s) in estimates.iter().enumerate() {
            let j = i / w * 2 * w + i % w;
            let [red, _, _, alpha] = values[j];
            let [metal, rough, ..] = values[j + w];
            if out[i + 3 * pixels][3] == 0. {
                if values[j] != [0.; 4] || values[j + w] != [0.; 4] {
                    return Err("nonempty material on miss".into());
                }
                continue;
            }
            if !(alpha == 1.
                && (red - 0.21586).abs() < 0.0001
                && (metal - 0.4).abs() < 0.0001
                && (rough - 32. / 255.).abs() < 0.0001)
            {
                return Err("invalid mixed material".into());
            }
            if s.key.is_some() {
                visible += 1;
            } else {
                blocked += 1;
            }
        }
        if visible == 0 || blocked == 0 {
            return Err("incomplete endpoint coverage".into());
        }
        println!("targets=8 visible={visible} blocked={blocked}");
    }
    for i in 0..pixels {
        if out[i + 3 * pixels][3] == 0. {
            continue;
        }
        let [slot, prim, u, v] = out[i + pixels];
        let p = prim as u32;
        let (depth, dx, dy) = if slot == N as f32 && p < 12 {
            body += 1;
            (
                0.25,
                [0., 0., -0.01, 0.01, 0.01, -0.01][p as usize / 2] * width,
                0.,
            )
        } else if slot < N as f32 && p < 128 {
            trees += 1;
            let tip = if p.is_multiple_of(2) {
                0.4 * u + v
            } else {
                1. - 0.6 * u - v
            };
            (
                0.5 + 0.002 * (p / 2) as f32 / 128.,
                -tip * 0.04 * 0.002 * width,
                0.02 * 0.002 * height,
            )
        } else {
            return Err("invalid hit".into());
        };
        let mv = out[i + 2 * pixels];
        if !out[i][3].is_finite() || !mv[0].is_finite() || !mv[1].is_finite() {
            return Err("invalid reconstruction".into());
        }
        err = err.max((out[i][3] - depth).abs());
        velocity = velocity
            .max((mv[0] - width / 8. - dx).abs())
            .max((mv[1] - dy).abs());
        hash = hash.wrapping_mul(16_777_619) ^ u64::from(slot.to_bits()) ^ i as u64;
    }
    println!(
        "{mode:?} fps={:.2} gpu={p50:.5} p95={p95:.5} p99={p99:.5} mem={:.2} trees={trees} actor={body} hash={hash:016x} error={err:.9} velocity={velocity:.6}",
        times.len() as f64 / wall,
        memory.report()
    );
    if trees == 0 || body == 0 || err > 1e-5 || velocity > 0.002 {
        return Err("incorrect primary or motion".into());
    }
    Ok(())
}
