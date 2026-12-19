//! Paired camera sweep. Time only GPU work and serial end-to-end rendering,
//! never shader compilation, file I/O, or the readback used to check quality.
use super::*;
use std::{io::Write, time::Instant};
pub(super) struct Scene<'a> {
    pub ctx: &'a tileink::NativeContext,
    pub device: &'a SamplingDevice,
    pub view: &'a QueryView,
    pub hits: &'a mut GpuVisibility,
    pub lamps: &'a mut GpuLights,
    pub world: Option<&'a GpuEnvironment>,
    pub sources: Vec<MeshLight>,
    pub key_light: f32,
    pub export: &'a Export,
    pub projection: Mat4,
    pub backend: &'static str,
    pub initial: Option<u64>,
}
pub(super) fn nrc_training_percent(cache: RadianceCache) -> Result<f32> {
    if matches!(cache, RadianceCache::Nrc { .. }) {
        match env::var("TRACE_NRC_TRAINING_PERCENT") {
            Ok(value) => return Ok(value.parse()?),
            Err(env::VarError::NotPresent) => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(RadianceCache::DEFAULT_NRC_TRAINING_PERCENT)
}
pub(super) fn schedule() -> Result<PathSchedule> {
    Ok(match env::var("TRACE_SCHEDULE").as_deref() {
        Ok("local") => PathSchedule::Local,
        Ok("wave") => PathSchedule::Wavefront,
        Ok("sorted") => PathSchedule::Sorted,
        Err(_) | Ok("mega" | "") => PathSchedule::Megakernel,
        _ => return Err("invalid TRACE_SCHEDULE".into()),
    })
}
pub(super) fn reuse() -> Result<TransportReuse> {
    Ok(match env::var("TRACE_REUSE").as_deref() {
        Ok("gi") => TransportReuse::Indirect,
        Ok("pt") => TransportReuse::Path,
        Ok("di") => TransportReuse::Direct,
        Ok("enhanced") => TransportReuse::Enhanced,
        Err(_) | Ok("off") => TransportReuse::Off,
        _ => return Err("unknown TRACE_REUSE".into()),
    })
}
pub(super) fn elapsed(job: tileink::NativeSubmission) -> Result<f64> {
    Ok(job
        .wait_with_gpu_time()?
        .ok_or("GPU timestamps unavailable")?
        .as_secs_f64()
        * 1000.)
}
impl Scene<'_> {
    fn render(
        &mut self,
        pt: &mut GpuTransport,
        filter: &mut Option<GpuRayFilter>,
        samples: u32,
        frame: u32,
        i: usize,
    ) -> Result<f64> {
        let key = &self.export.cameras[i];
        if let Some(env) = self.world {
            self.lamps.set_environment(Some(key.world(env)?))?;
        }
        let level = key.key_light.unwrap_or(1.);
        if self.key_light != level {
            for light in &mut self.sources {
                let mesh = &self.export.meshes[light.instance as usize - 1];
                if mesh.name == "Softbox" {
                    light.emission = mesh.emission.map(|c| c * level);
                }
            }
            self.lamps.set_mesh_lights(&self.sources)?;
            self.key_light = level;
        }
        let vp = self.projection
            * glam::camera::rh::view::look_at_mat4(key.eye.into(), key.target.into(), Vec3::Z);
        let mut ms = elapsed(self.hits.run(
            self.view,
            PrimaryCamera {
                view_projection: vp,
                ..Default::default()
            },
        )?)?;
        let reuse = reuse()?;
        let options = TransportSettings {
            frame,
            reuse,
            rays: ReferenceSettings {
                samples,
                max_bounces: self.export.bounces,
                seed: self.export.seed,
                ..Default::default()
            },
            ..Default::default()
        };
        let job = pt.render(self.view, self.hits, self.lamps, options)?;
        if let Some(s) = pt.take_sampling_submission() {
            ms += elapsed(s)?;
        }
        for s in pt.drain_chunks() {
            ms += elapsed(s)?;
        }
        if let Some(s) = pt.take_transport_submission() {
            ms += elapsed(s)?;
        }
        ms += elapsed(job)?;
        if let Some(filter) = filter {
            ms += elapsed(filter.run(
                self.hits,
                pt,
                FilterCamera {
                    view: glam::camera::rh::view::look_at_mat4(
                        key.eye.into(),
                        key.target.into(),
                        Vec3::Z,
                    ),
                    projection: self.projection,
                    jitter: [0.; 2],
                    generation: 0,
                },
            )?)?;
        }
        Ok(ms)
    }
    pub fn run(mut self, root: &std::path::Path) -> Result<()> {
        fs::create_dir_all(root)?;
        let backend = self.backend;
        let mut file = fs::File::create(root.join(format!("{backend}.csv")))?;
        writeln!(
            file,
            "spp,frames,fps,median,p95,p99,peak_bytes,initial_bytes"
        )?;
        let mut pt = GpuTransport::new(self.hits)?;
        if let Ok(target) = env::var("TRACE_TARGET_ERROR") {
            pt.adaptive_target_error = target.parse()?;
        }
        let fx = env::var("TRACE_FX").unwrap_or_default();
        pt.secondary_motion = match env::var("TRACE_OPTICS").as_deref() {
            Ok("on") => true,
            Ok("off") => false,
            Err(_) => fx == "rr",
            _ => return Err("invalid TRACE_OPTICS".into()),
        };
        pt.joint_mis = env::var("TRACE_LIGHTING").as_deref() != Ok("conditional");
        pt.path_guiding = env::var("TRACE_GUIDING").as_deref() == Ok("on");
        pt.capture_chunks(true);
        pt.schedule = schedule()?;
        pt.vertex_merging = fx == "vcm";
        pt.photon_radius = match fx.as_str() {
            "photons" => 0.025,
            "vcm" => 0.008,
            _ => 0.,
        };
        pt.caustic_splitting = matches!(fx.as_str(), "caustics" | "caustics4");
        pt.caustic_branches = if fx == "caustics4" { 4 } else { 2 };
        let cache = match fx.as_str() {
            "nrc" | "nrc4" => RadianceCache::Nrc { extent: 2. },
            "sharc" | "sharc4" => RadianceCache::Sharc,
            _ => RadianceCache::Native,
        };
        pt.cache_interval = if matches!(fx.as_str(), "nrc4" | "sharc4") {
            4
        } else {
            1
        };
        pt.set_nrc_training_percent(nrc_training_percent(cache)?);
        pt.set_cache(cache);
        if pt.secondary_motion && matches!(fx.as_str(), "rr" | "reblur" | "relax") {
            self.hits.enable_secondary_motion();
        } else if !fx.is_empty() {
            self.hits.enable_motion();
        }
        let mut filter = match fx.as_str() {
            "reblur" => Some(RayFilter::Reblur),
            "relax" => Some(RayFilter::Relax),
            "rr" => Some(RayFilter::RayReconstruction(RayModel::Default)),
            _ => None,
        }
        .map(|f| GpuRayFilter::new(self.hits, f))
        .transpose()?;
        pt.split_signals = fx == "split" || filter.is_some();
        pt.sampling = match env::var("TRACE_SAMPLING").as_deref() {
            Ok("stratified") => PathSampling::Stratified,
            Ok("adaptive") => PathSampling::Adaptive,
            Ok("blue") => PathSampling::BlueNoise,
            Err(_) | Ok("independent") => PathSampling::Independent,
            _ => return Err("unknown TRACE_SAMPLING".into()),
        };
        let n = self.export.cameras.len();
        if n == 0 {
            return Err("missing cameras".into());
        }
        // A one-frame export otherwise never exercises trained guiding or
        // early stopping. Keep these deterministic frames outside timings.
        let settle: u32 = env::var("TRACE_SETTLE")
            .unwrap_or_else(|_| "0".into())
            .parse()?;
        if settle != 0 && n != 1 {
            return Err("TRACE_SETTLE requires a fixed camera".into());
        }
        let frames: u32 = env::var("TRACE_FRAMES")
            .unwrap_or_else(|_| "120".into())
            .parse()?;
        if frames < 1 {
            return Err("invalid frame count".into());
        }
        let single = env::var("TRACE_SPP")
            .ok()
            .map(|s| s.parse::<u32>())
            .transpose()?;
        if single.is_some_and(|n| !(1..=65536).contains(&n)) {
            return Err("invalid TRACE_SPP".into());
        }
        self.render(&mut pt, &mut filter, single.unwrap_or(1), 0, 0)?;
        println!(
            "transport schedule {:?}",
            pt.active_schedule().ok_or("missing schedule")?
        );
        let warm = Instant::now();
        while warm.elapsed() < std::time::Duration::from_secs(1) {
            self.render(&mut pt, &mut filter, single.unwrap_or(8), 1, 0)?;
        }
        let counts = [1, 2, 4, 8, 16];
        for &samples in single
            .as_ref()
            .map_or(counts.as_slice(), std::slice::from_ref)
        {
            let mut times = Vec::new();
            let mut wall = 0.;
            let mut peak = 0;
            for j in 0..frames + 12 {
                let k = j as usize % (2 * n);
                let now = Instant::now();
                let ms = self.render(&mut pt, &mut filter, samples, j, k.min(2 * n - 1 - k))?;
                if j >= 12 {
                    wall += now.elapsed().as_secs_f64();
                    times.push(ms);
                    peak = peak.max(
                        self.ctx
                            .memory_usage()
                            .ok_or("memory telemetry unavailable")?
                            .used_bytes,
                    );
                }
            }
            times.sort_by(f64::total_cmp);
            let q = |pct: usize| times[(times.len() * pct).div_ceil(100) - 1];
            writeln!(
                file,
                "{samples},{frames},{:.3},{:.6},{:.6},{:.6},{peak},{}",
                f64::from(frames) / wall,
                q(50),
                q(95),
                q(99),
                self.initial.ok_or("missing initial memory")?
            )?;
            if env::var_os("TRACE_TIMINGS_ONLY").is_some() {
                continue;
            }
            // Explicit camera cut separates measurement and capture.
            // Resetting only the filter leaves receiver and reservoir history.
            self.hits
                .run(
                    self.view,
                    PrimaryCamera {
                        generation: u64::MAX,
                        ..Default::default()
                    },
                )?
                .wait()?;
            if let Some(f) = filter.as_mut() {
                f.reset();
            }
            if cache != RadianceCache::Native {
                pt.set_cache(cache);
                for warm in 0..24 {
                    self.render(&mut pt, &mut filter, samples, warm + 76, 0)?;
                }
            }
            for frame in 0..settle {
                self.render(&mut pt, &mut filter, samples, frame, 0)?;
            }
            for i in 0..n {
                self.render(&mut pt, &mut filter, samples, settle + i as u32, i)?;
                if let Some(history) = pt.allocation_history() {
                    // Read the actual path counts after all timed submissions.
                    let counts = self.device.read_f32(history)?;
                    let mut paths = 0_u64;
                    let mut reduced = 0;
                    let mut extra = 0;
                    for pixel in &counts {
                        let n = pixel[3];
                        if !n.is_finite() || n.fract() != 0. || n < 1. || n > 2. * samples as f32 {
                            return Err("invalid adaptive path count".into());
                        }
                        paths += n as u64;
                        reduced += usize::from(n < samples as f32);
                        extra += usize::from(n > samples as f32);
                    }
                    if paths > u64::from(samples) * counts.len() as u64 {
                        return Err("adaptive budget exceeded".into());
                    }
                    fs::write(
                        root.join(format!("{backend}-{samples}-{i}.paths")),
                        format!("{paths},{reduced},{extra}\n"),
                    )?;
                }
                let rgba = self.device.read_f32(pt.output().ok_or("missing output")?)?;
                if pt.split_signals {
                    let a = self.device.read_f32(
                        pt.signals(self.hits)
                            .and_then(|s| s.split)
                            .ok_or("missing guides")?,
                    )?;
                    let n = rgba.len();
                    if a.len() != 6 * n || a.iter().flatten().any(|x| !x.is_finite()) {
                        return Err("invalid guides".into());
                    }
                    for (p, color) in rgba.iter().enumerate() {
                        for c in 0..3 {
                            if (a[p][c] + a[p + n][c] + a[p + 5 * n][c] - color[c]).abs()
                                > 0.0001 * (1. + color[c].abs())
                            {
                                return Err("signal sum mismatch".into());
                            }
                        }
                    }
                }
                let rgba = if let Some(f) = filter.as_ref() {
                    self.device
                        .read_f32(f.output().ok_or("missing filtered result")?)?
                } else {
                    rgba
                };
                if let Some((pixel, value)) = rgba
                    .iter()
                    .enumerate()
                    .find(|(_, p)| p[3] != 1. || !p.iter().all(|v| v.is_finite()))
                {
                    let width = self.export.width as usize;
                    return Err(format!(
                        "{backend}, {samples} spp frame {i}, invalid sample at ({}, {}): {value:?}",
                        pixel % width,
                        pixel / width
                    )
                    .into());
                }
                let rgb: Vec<_> = rgba
                    .iter()
                    .flat_map(|p| p[..3].iter().flat_map(|x| x.to_le_bytes()))
                    .collect();
                fs::write(root.join(format!("{backend}-{samples}-{i}.rgb")), rgb)?;
            }
            println!("{backend} {samples} spp {:.3} ms", q(50));
        }
        Ok(())
    }
}
