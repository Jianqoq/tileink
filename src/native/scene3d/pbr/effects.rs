//! Optional linear HDR processing per PBR viewport. All strengths default to
//! zero. Processing happens before reconstruction and the Canvas overlay.
mod fog;
mod pipeline;
mod upscale;
use super::super::aa::Motion;
use super::super::resolution::Plan;
use super::{
    Frame, NativeContext, NativeError, NativeShaderBatch, NativeTexture, Rc, Renderer3D, graphics,
    invalid,
};
use crate::{ShaderPipeline, ShaderTextureFormat as F};

/// Per-view sampling budget for shadowed in-scattering only. The analytic
/// extinction integral and the scene's visibility range are independent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FogQuality {
    Low,
    Medium,
    #[default]
    High,
    Ultra,
}
impl FogQuality {
    pub const ALL: [Self; 4] = [Self::Low, Self::Medium, Self::High, Self::Ultra];
    #[must_use]
    pub const fn samples(self) -> u32 {
        match self {
            Self::Low => 8,
            Self::Medium => 16,
            Self::High => 32,
            Self::Ultra => 64,
        }
    }
}

#[test]
fn shadowed_fog_budget_never_enables_fog_or_changes_extinction() {
    assert_eq!(FogQuality::ALL.map(FogQuality::samples), [8, 16, 32, 64]);
    assert_eq!(Effects::default().fog_quality, FogQuality::High);
    for fog_quality in FogQuality::ALL {
        let mut e = Effects {
            fog_quality,
            ..Default::default()
        };
        assert!(!e.enabled());
        e.fog = 0.012;
        assert!(e.enabled() && e.valid());
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Effects {
    /// Horizon search distance in world units.
    pub gtao: f32,
    /// Specular reflection strength in [0,1].
    pub reflections: f32,
    /// Linear bloom gain above the exposure-adjusted white point.
    pub bloom: f32,
    /// Defocus radius in pixels for a unit relative focus error.
    pub aperture: f32,
    /// Focus plane distance along the view axis.
    pub focus: f32,
    /// Fraction of the previous frame interval to expose.
    pub shutter: f32,
    /// Extinction coefficient at world height zero, in inverse world units.
    pub fog: f32,
    pub fog_quality: FogQuality,
    /// Positive distance in metres enables the volumetric grid. Zero
    /// keeps the analytical height fog path and allocates no froxels.
    pub volume_range: f32,
    /// Local spheres in world space (center xyz, radius). The matching
    /// density is peak extinction per metre, tapering smoothly to zero.
    pub fog_spheres: [[f32; 4]; 4],
    pub fog_density: [f32; 4],
}
impl Default for Effects {
    fn default() -> Self {
        Self {
            gtao: 0.,
            reflections: 0.,
            bloom: 0.,
            aperture: 0.,
            focus: 3.,
            shutter: 0.,
            fog: 0.,
            fog_quality: FogQuality::default(),
            volume_range: 0.,
            fog_spheres: [[0.; 4]; 4],
            fog_density: [0.; 4],
        }
    }
}
impl Effects {
    #[must_use]
    pub const fn enabled(self) -> bool {
        self.geometry()
            || self.bloom > 0.
            || self.aperture > 0.
            || self.shutter > 0.
            || self.fog > 0.
            || self.volume_range > 0.
    }
    const fn geometry(self) -> bool {
        self.reflections > 0.
    }
    /// Check serialized and programmatic values before allocating any GPU work.
    #[must_use]
    pub fn valid(self) -> bool {
        (0.0..=1.0).contains(&self.reflections)
            && (0.0..=1.0).contains(&self.shutter)
            && (0.0..=32.).contains(&self.aperture)
            && (0.0..=16.).contains(&self.bloom)
            && (0.0..=1e4).contains(&self.fog)
            && (self.volume_range == 0. || (0.1..=20000.).contains(&self.volume_range))
            && self.fog_spheres.iter().zip(self.fog_density).all(|(s, d)| {
                s.iter().all(|x| x.is_finite())
                    && (0.0..=20000.).contains(&s[3])
                    && (0.0..=10000.).contains(&d)
                    && (d == 0. || s[3] > 0.)
            })
            && (0.0..=1e6).contains(&self.gtao)
            && (1e-5..=1e8).contains(&self.focus)
    }
}
impl Renderer3D {
    /// Configure this view. Switches that change the image invalidate reconstruction.
    /// # Errors
    /// Rejects non-finite or out-of-range coefficients without modifying the view.
    pub fn set_effects(&mut self, effects: Effects) -> Result<(), NativeError> {
        if !effects.valid() {
            return Err(invalid("invalid PBR effect coefficients"));
        }
        if effects != self.effects {
            self.effects = effects;
            self.reset_history();
            if !effects.enabled()
                && let Some(targets) = self.pbr.as_mut()
            {
                targets.effects = None;
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Lighting {
    None,
    Fog,
    Geometry,
}
#[derive(Clone, Copy, PartialEq)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "Independent render passes are selected when compiling the graph"
)]
pub(super) struct Key {
    samples: u32,
    light: Lighting,
    volume: Option<FogQuality>,
    motion: bool,
    bloom: bool,
    warp: bool,
    opaque: bool,
    sky: bool,
    rr: bool,
    plan: Plan,
}
impl Key {
    #[allow(
        clippy::fn_params_excessive_bools,
        reason = "Independent optional attachments and active passes"
    )]
    pub(super) fn new(
        e: Effects,
        samples: u32,
        warp: bool,
        transparent: bool,
        sky: bool,
        reconstruction: (bool, Plan),
    ) -> Self {
        let (rr, plan) = reconstruction;
        let light = if e.geometry() {
            Lighting::Geometry
        } else if e.fog > 0. || e.volume_range > 0. || sky {
            Lighting::Fog
        } else {
            Lighting::None
        };
        let motion = plan.active() || e.shutter > 0.;
        Self {
            samples,
            light,
            motion,
            volume: (e.volume_range > 0.).then_some(e.fog_quality),
            bloom: e.bloom > 0.,
            warp: warp && (plan.active() || e.shutter > 0.),
            opaque: !transparent,
            sky,
            rr,
            plan,
        }
    }
    fn reconstruct(self) -> bool {
        self.rr || self.plan.active()
    }
    fn geometry(self) -> bool {
        self.light == Lighting::Geometry
    }
    fn lighting(self) -> bool {
        self.light != Lighting::None
    }
    const fn velocity(self) -> bool {
        self.motion
    }
}

pub(super) struct Filters {
    pub key: Key,
    pub surface: Option<Rc<graphics::Surface>>,
    pub hdr: NativeTexture,
    pub normals: Option<NativeTexture>,
    pub objects: Option<NativeTexture>,
    pub motion: Motion,
    volume: Option<fog::Grid>,
    intermediate: Vec<NativeTexture>,
    pipeline: ShaderPipeline,
    before_rr: Option<ShaderPipeline>,
    scale: Option<upscale::Scale>,
}

#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
struct Params {
    camera: [[f32; 4]; 4],
    inverse: [[f32; 4]; 4],
    eye: [f32; 4],
    light: [f32; 4],
    energy: [f32; 4],
    extent: [f32; 4],
    lens: [f32; 4],
    strength: [f32; 4],
    sky: [f32; 4],
    visibility_grid: [f32; 4],
    transport: [f32; 4],
    sea: [f32; 4],
    absorption: [f32; 4],
    rays: [f32; 4],
    wakes: [super::Wake; 4],
    volume: [f32; 4],
}

impl Filters {
    pub fn new(
        ctx: &NativeContext,
        size: [u32; 2],
        key: Key,
        program: graphics::Program,
    ) -> Result<Self, NativeError> {
        let surface = if key.opaque {
            let spec = graphics::SurfaceKey {
                guides: false,
                size,
                program,
                blend: false,
                hdr: true,
                samples: key.samples,
            };
            Some(Rc::new(
                ctx.adapter
                    .graphics_surface(spec, &ctx.pipelines)
                    .map_err(NativeError::Recording)?,
            ))
        } else {
            None
        };
        let rgba = || ctx.create_texture(size[0], size[1]);
        let mut intermediate = Vec::new();
        for (active, extent) in [
            (key.lighting(), size),
            (key.reconstruct(), key.plan.output),
            (key.bloom, key.plan.output),
        ] {
            if active {
                intermediate.push(ctx.create_texture_format(extent, 1, false, F::Rgba16Float)?);
            }
        }
        Ok(Self {
            key,
            surface,
            hdr: ctx.create_texture_format(size, 1, false, F::Rgba16Float)?,
            normals: key.geometry().then(rgba).transpose()?,
            objects: key.velocity().then(rgba).transpose()?,
            motion: Motion::default(),
            volume: key
                .volume
                .map(|q| fog::Grid::new(ctx, size, q, key.sky))
                .transpose()?,
            intermediate,
            scale: key
                .plan
                .active()
                .then(|| upscale::Scale::new(ctx, key))
                .transpose()?,
            before_rr: (key.lighting() && key.reconstruct())
                .then(|| pipeline::build(size, key, true))
                .transpose()
                .map_err(|e| invalid(&e.to_string()))?,
            pipeline: pipeline::build(key.plan.output, key, false)
                .map_err(|e| invalid(&e.to_string()))?,
        })
    }
    pub fn display_depth(&self) -> Option<&NativeTexture> {
        self.scale.as_ref().map(|s| &s.depth)
    }
    pub fn reset_motion(&mut self) {
        self.motion = Motion::default();
        if let Some(v) = &mut self.volume {
            v.reset();
        }
        if let Some(s) = &self.scale {
            s.reset();
        }
    }
    pub fn display_bytes(&self) -> u64 {
        let key = self.key;
        self.volume.as_ref().map_or(0, fog::Grid::bytes)
            + key.plan.output_pixels()
                * (8 * u64::from(key.bloom)
                    + 8 * u64::from(key.reconstruct())
                    + self
                        .scale
                        .as_ref()
                        .map_or(0, upscale::Scale::bytes_per_output))
    }
    pub fn bytes(&self) -> u64 {
        let k = self.key;
        8 + 4 * u64::from(k.geometry())
            + 4 * u64::from(k.velocity())
            + 8 * u64::from(k.lighting())
            + 16 * u64::from(k.plan.active())
            + if k.opaque {
                if k.samples > 1 {
                    12 * u64::from(k.samples)
                } else {
                    4
                }
            } else {
                0
            }
    }
    pub fn record(
        &self,
        batch: &mut NativeShaderBatch,
        f: &Frame<'_>,
        submissions: &mut Vec<crate::NativeSubmission>,
        settings: Settings<'_>,
        out: &NativeTexture,
    ) -> Result<(), NativeError> {
        let Settings {
            effects: e,
            all_unlit,
            ids,
            jitter,
            rays,
            paths,
            index,
        } = settings;
        let [w, h] = f.targets.size;
        let header = &f.table[0];

        let mut params = Params {
            camera: f.camera.to_cols_array_2d(),
            inverse: f.camera.inverse().to_cols_array_2d(),
            eye: header[12],
            light: header[13],
            energy: [
                header[14][0],
                header[14][1],
                header[14][2],
                if self.key.warp { 1. } else { 0. },
            ],
            extent: [w as f32, h as f32, jitter[0], jitter[1]],
            lens: [
                e.aperture,
                e.focus,
                e.shutter,
                f32::from(all_unlit && header[94][0] == 0.),
            ],
            strength: [
                f32::from(f.targets.planar.is_some()),
                e.reflections,
                e.bloom,
                e.fog,
            ],
            // Without a prepared sky the binding is a depth placeholder.
            // Never address its texels as a packed irradiance atlas.
            sky: [
                header[94][0],
                header[94][1],
                if self.key.sky { header[94][2] } else { 0. },
                header[94][3],
            ],
            visibility_grid: header[5],
            transport: header[4],
            sea: header[95],
            absorption: header[96],
            rays: header[97],
            wakes: f.wakes,
            volume: self
                .volume
                .as_ref()
                .map_or([0.; 4], |v| v.shape(e.volume_range)),
        };
        let depth = f
            .targets
            .depth
            .as_ref()
            .ok_or_else(|| invalid("missing view depth"))?;
        let original = params;
        let add_lighting = |batch: &mut NativeShaderBatch,
                            args: &mut Vec<crate::NativeShaderResource>|
         -> Result<(), NativeError> {
            args.push(batch.import_texture(self.normals.as_ref().unwrap_or(depth))?);
            args.push(batch.import_texture(if self.key.sky { f.sky } else { depth })?);
            args.push(batch.import_texture(f.ray_visibility.as_ref().unwrap_or(&self.hdr))?);
            args.push(batch.import_texture(f.sea.unwrap_or(if self.key.sky {
                f.sky
            } else {
                depth
            }))?);
            args.push(batch.import_texture(f.targets.planar.as_ref().unwrap_or(depth))?);
            args.push(
                batch.import_texture(f.cloud_view.unwrap_or(if self.key.sky {
                    f.sky
                } else {
                    depth
                }))?,
            );
            args.push(batch.import_texture(f.rays.as_ref().unwrap_or(&self.hdr))?);
            if let Some(v) = &self.volume {
                args.push(v.record(
                    batch,
                    &original,
                    f,
                    e,
                    &self.hdr,
                    [args[0], args[5], args[6]],
                )?);
            }
            Ok(())
        };
        // RR needs the whole lit frame, including procedural sky and water,
        // before exposure, lens effects, bloom, particles or UI. Keep coverage
        // separately because NGX only reconstructs RGB.
        let mut images = self.intermediate.iter();
        let mut lit = &self.hdr;
        if let Some(pipeline) = &self.before_rr {
            let start = std::time::Instant::now();
            lit = images.next().ok_or_else(|| invalid("missing lit image"))?;
            let mut b = NativeShaderBatch::new(f.ctx);
            let mut args = vec![
                b.buffer(bytemuck::bytes_of(&params).to_vec())?,
                b.import_texture(&self.hdr)?,
                b.import_texture(depth)?,
                b.overwrite_texture(lit)?,
            ];
            add_lighting(&mut b, &mut args)?;
            b.record(pipeline, &args)?;
            submissions.push(b.submit()?.measured("Environment and atmosphere", start, 0));
        }
        // Generate native input-resolution guides before either NGX pass.
        // RR consumes the same moving-object vectors and performs its own scaling.
        let mut resolved = None;
        if let Some(scale) = &self.scale {
            resolved = scale.prepare(f, self, lit, &params, index, submissions)?;
            let [ow, oh] = self.key.plan.output;
            params.extent = [ow as f32, oh as f32, jitter[0], jitter[1]];
        }
        if self.key.rr {
            let (result, work) = if let Some(paths) = paths {
                paths.resolve(f.ctx, lit)?
            } else {
                rays.ok_or_else(|| invalid("missing ray scene"))?.resolve(
                    f.ctx,
                    lit,
                    self.scale.as_ref().map(|s| &s.motion),
                )?
            };
            submissions.push(work);
            resolved = Some(result);
        }
        let mut args = vec![
            batch.buffer(bytemuck::bytes_of(&params).to_vec())?,
            batch.import_texture(resolved.as_ref().unwrap_or(lit))?,
            batch.import_texture(depth)?,
            batch.import_texture(out)?,
        ];
        if self.key.reconstruct() {
            args.push(batch.import_texture(lit)?);
            if let Some(s) = &self.scale {
                args.push(batch.overwrite_texture(&s.depth)?);
                args.push(batch.import_texture(&s.motion)?);
            }
        } else if self.key.lighting() {
            add_lighting(batch, &mut args)?;
        }
        if self.key.velocity() && self.scale.is_none() {
            let motion = &self.motion;
            args.push(batch.import_texture(ids.ok_or_else(|| invalid("missing motion ids"))?)?);
            args.push(batch.buffer(bytemuck::cast_slice(&motion.table).to_vec())?);
            let delta = f
                .targets
                .warp
                .as_ref()
                .filter(|_| self.key.warp)
                .map_or(depth, |(_, t)| t);
            args.push(batch.import_texture(delta)?);
        }
        for image in images {
            args.push(batch.overwrite_texture(image)?);
        }
        batch.record(&self.pipeline, &args)
    }
}
#[derive(Clone, Copy)]
pub(super) struct Settings<'a> {
    pub effects: Effects,
    pub all_unlit: bool,
    pub ids: Option<&'a NativeTexture>,
    pub jitter: [f32; 2],
    pub rays: Option<&'a super::trace::gpu::hybrid::Hybrid>,
    pub paths: Option<&'a super::trace::gpu::path::Live>,
    pub index: u32,
}

/// Reuse the raw visibility attachment instead of allocating a 3D map.
/// Logarithmic slices match the froxel integrator's distribution.
pub(super) fn visibility_grid([w, h]: [u32; 2], fx: Effects) -> [f32; 4] {
    let [gx, gy, layers] = if fx.volume_range > 0. {
        fog::dimensions([w, h], fx.fog_quality)
    } else {
        [(w / 8).max(1), (h / 8).max(1), fx.fog_quality.samples()]
    };
    let n = layers.min(w * h / (gx * gy));
    let range = if fx.volume_range > 0. {
        fx.volume_range
    } else {
        20000.
    };
    [gx as f32, gy as f32, n as f32, (range + 1.).log2()]
}
#[test]
fn fog_ray_work_fits_the_raw_guide_even_at_odd_extents() {
    for size in [[1, 1], [1, 4096], [513, 257], [1920, 1080]] {
        for fog_quality in FogQuality::ALL {
            for volume_range in [0., 200.] {
                let [x, y, z, _] = visibility_grid(
                    size,
                    Effects {
                        fog_quality,
                        volume_range,
                        ..Default::default()
                    },
                );
                assert!(z >= 1. && (x * y * z) as u32 <= size[0] * size[1]);
            }
        }
    }
}
