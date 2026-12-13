//! Optional linear HDR processing per PBR viewport. All strengths default to
//! zero. Processing happens before reconstruction and the Canvas overlay.
mod pipeline;
use super::super::aa::{Motion, Post};
use super::{
    Frame, NativeContext, NativeError, NativeShaderBatch, NativeTexture, Rc, Renderer3D, graphics,
    invalid,
};
use crate::{ShaderPipeline, ShaderTextureFormat as F};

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
        }
    }
}
impl Effects {
    pub(super) const fn enabled(self) -> bool {
        self.geometry()
            || self.bloom > 0.
            || self.aperture > 0.
            || self.shutter > 0.
            || self.fog > 0.
    }
    const fn geometry(self) -> bool {
        self.gtao > 0. || self.reflections > 0.
    }
    /// Check serialized and programmatic values before allocating any GPU work.
    #[must_use]
    pub fn valid(self) -> bool {
        (0.0..=1.0).contains(&self.reflections)
            && (0.0..=1.0).contains(&self.shutter)
            && (0.0..=32.).contains(&self.aperture)
            && (0.0..=16.).contains(&self.bloom)
            && (0.0..=1e4).contains(&self.fog)
            && (0.0..=1e6).contains(&self.gtao)
            && (1e-5..=1e8).contains(&self.focus)
    }
}
impl Renderer3D {
    /// Configure this view. Switches that change the image invalidate TAA.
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
enum Velocity {
    None,
    Temporal,
    Standalone,
}
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Key {
    samples: u32,
    light: Lighting,
    motion: Velocity,
    bloom: bool,
    warp: bool,
    opaque: bool,
}
impl Key {
    pub(super) fn new(e: Effects, samples: u32, taa: bool, warp: bool, transparent: bool) -> Self {
        let light = if e.geometry() {
            Lighting::Geometry
        } else if e.fog > 0. {
            Lighting::Fog
        } else {
            Lighting::None
        };
        let motion = if e.shutter == 0. {
            Velocity::None
        } else if taa {
            Velocity::Temporal
        } else {
            Velocity::Standalone
        };
        Self {
            samples,
            light,
            motion,
            bloom: e.bloom > 0.,
            warp: warp && e.shutter > 0.,
            opaque: !transparent,
        }
    }
    fn geometry(self) -> bool {
        self.light == Lighting::Geometry
    }
    fn lighting(self) -> bool {
        self.light != Lighting::None
    }
    fn velocity(self) -> bool {
        self.motion != Velocity::None
    }
    fn own_motion(self) -> bool {
        self.motion == Velocity::Standalone
    }
}

pub(super) struct Filters {
    pub key: Key,
    pub surface: Option<Rc<graphics::Surface>>,
    pub hdr: NativeTexture,
    pub normals: Option<NativeTexture>,
    pub objects: Option<NativeTexture>,
    pub motion: Motion,
    intermediate: Vec<NativeTexture>,
    pipeline: ShaderPipeline,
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
        Ok(Self {
            key,
            surface,
            hdr: ctx.create_texture_format(size, 1, false, F::Rgba16Float)?,
            normals: key.geometry().then(rgba).transpose()?,
            objects: key.own_motion().then(rgba).transpose()?,
            motion: Motion::default(),
            intermediate: [key.lighting(), key.bloom]
                .into_iter()
                .filter(|needed| *needed)
                .map(|_| ctx.create_texture_format(size, 1, false, F::Rgba16Float))
                .collect::<Result<_, _>>()?,
            pipeline: pipeline::build(size, key).map_err(|e| invalid(&e.to_string()))?,
        })
    }
    pub fn bytes(&self) -> u64 {
        let k = self.key;
        8 + 4 * u64::from(k.geometry())
            + 4 * u64::from(k.own_motion())
            + 8 * u64::from(k.lighting())
            + 8 * u64::from(k.bloom)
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
        settings: Settings<'_>,
        out: &NativeTexture,
    ) -> Result<(), NativeError> {
        let Settings {
            effects: e,
            all_unlit,
            ids,
            post,
        } = settings;
        let [w, h] = f.targets.size;
        let header = &f.table[0];
        let jitter = post.jitter();
        let params = Params {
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
                if all_unlit { 1. } else { 0. },
            ],
            strength: [e.gtao, e.reflections, e.bloom, e.fog],
        };
        let depth = f
            .targets
            .depth
            .as_ref()
            .ok_or_else(|| invalid("missing view depth"))?;
        let mut args = vec![
            batch.buffer(bytemuck::bytes_of(&params).to_vec())?,
            batch.import_texture(&self.hdr)?,
            batch.import_texture(depth)?,
            batch.import_texture(out)?,
        ];
        if self.key.lighting() {
            args.push(batch.import_texture(self.normals.as_ref().unwrap_or(depth))?);
        }
        if self.key.velocity() {
            let motion = if self.key.own_motion() {
                &self.motion
            } else {
                post.motion().ok_or_else(|| invalid("missing motion"))?
            };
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
        for image in &self.intermediate {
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
    pub post: &'a Post,
}
