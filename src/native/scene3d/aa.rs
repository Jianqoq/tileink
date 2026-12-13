//! View-local reconstruction after tone mapping and before retained UI.
//! History is updated in queue order in the same batch as the resolve.
use super::{Mat4, NativeContext, NativeError, NativeTexture, Renderer3D, Vec3, invalid};
use crate::native::runtime::compute::TextureCopy;
use crate::{NativeShaderBatch, NativeShaderResource, ShaderPipeline};
mod motion;
pub(super) use motion::Motion;
mod pipeline;

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum AntiAliasing {
    #[default]
    Off,
    Fxaa,
    Smaa,
    Taa,
}

/// Hardware raster coverage. Use the same count for color and depth.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u32)]
pub enum Msaa {
    #[default]
    Off = 1,
    X2 = 2,
    X4 = 4,
    X8 = 8,
}
impl Msaa {
    #[must_use]
    pub const fn samples(self) -> u32 {
        self as u32
    }
}
impl NativeContext {
    /// Query the intersection of RGBA8, HDR and depth attachment support.
    /// A transparent draw can switch a viewport to HDR at any time.
    #[must_use]
    pub fn supports_msaa(&self, mode: Msaa) -> bool {
        mode == Msaa::Off || self.adapter.supports_samples(mode.samples())
    }
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    jitter: [f32; 4],
    extent: [u32; 4],
}

#[derive(Default)]
pub(super) struct Post {
    mode: AntiAliasing,
    storage: Option<Storage>,
    camera: Mat4,
    jitter: [f32; 4],
}
struct Storage {
    size: [u32; 2],
    pipeline: ShaderPipeline,
    color: NativeTexture,
    smaa: Option<Spatial>,
    history: Option<History>,
}
struct Spatial {
    edges: NativeTexture,
    weights: NativeTexture,
    lookup: NativeTexture,
}
impl Spatial {
    fn lookup(ctx: &NativeContext) -> Result<NativeTexture, NativeError> {
        // SMAA 1x only uses the zero-offset slice of the AreaTex atlas.
        let area = include_bytes!("../../shaders/smaa/AreaTex.bin");
        let search = include_bytes!("../../shaders/smaa/SearchTex.bin");
        let mut pixels = vec![0u8; 160 * 96 * 4];
        for (dst, src) in pixels
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(area.as_chunks::<2>().0)
        {
            dst[..2].copy_from_slice(src);
        }
        for (i, &v) in search.iter().enumerate() {
            pixels[4 * ((80 + i / 64) * 160 + i % 64)] = v;
        }
        let lookup = ctx.create_texture(160, 96)?;
        // Retire the one-time upload before publishing the immutable atlas.
        lookup.upload_rgba8(pixels)?.wait()?;
        Ok(lookup)
    }
    fn new(
        ctx: &NativeContext,
        [w, h]: [u32; 2],
        prior: Option<&Self>,
    ) -> Result<Self, NativeError> {
        let lookup = match prior {
            Some(s) => s.lookup.clone(),
            None => Self::lookup(ctx)?,
        };
        Ok(Self {
            edges: ctx.create_texture(w, h)?,
            weights: ctx.create_texture(w, h)?,
            lookup,
        })
    }
}
struct History {
    color: NativeTexture,
    depth: NativeTexture,
    warp: Option<NativeTexture>,
    warp_pipeline: Option<ShaderPipeline>,
    objects: NativeTexture,
    prior_objects: NativeTexture,
    motion: motion::Motion,
    frame: u32,
}

impl Renderer3D {
    /// Select a reconstruction filter for deferred lighting. Switching modes
    /// releases old attachments and invalidates history. Defaults to off.
    pub fn set_anti_aliasing(&mut self, mode: AntiAliasing) {
        if self.post.mode != mode {
            self.post = Post {
                mode,
                ..Post::default()
            };
        }
    }

    /// Reset temporal sampling after cuts or discontinuous changes to assets and
    /// lighting. Ordinary camera motion is reprojected from world positions.
    pub fn reset_history(&mut self) {
        if let Some(t) = &mut self.pbr {
            t.reset_motion();
        }
        if let Some(h) = self.post.storage.as_mut().and_then(|s| s.history.as_mut()) {
            h.frame = 0;
            h.motion = Motion::default();
        }
    }
}

impl AntiAliasing {
    /// Lookup storage which does not scale with the output resolution.
    #[must_use]
    pub const fn lookup_bytes(self) -> u64 {
        if matches!(self, Self::Smaa) {
            160 * 96 * 4
        } else {
            0
        }
    }
    /// Additional logical RGBA8 attachments held by one lit viewport.
    #[must_use]
    pub const fn bytes_per_pixel(self) -> u64 {
        match self {
            Self::Off => 0,
            Self::Fxaa => 4,
            Self::Smaa => 12,
            Self::Taa => 20,
        }
    }
}
impl Post {
    pub(super) fn motion(&self) -> Option<&Motion> {
        self.storage.as_ref()?.history.as_ref().map(|h| &h.motion)
    }
    pub(super) const fn jitter(&self) -> [f32; 4] {
        self.jitter
    }
    pub(super) const fn mode(&self) -> AntiAliasing {
        self.mode
    }
    pub(super) fn begin(
        &mut self,
        ctx: &NativeContext,
        size: [u32; 2],
        camera: Mat4,
    ) -> Result<Mat4, NativeError> {
        if self.mode == AntiAliasing::Off {
            return Ok(camera);
        }
        if self.storage.as_ref().is_none_or(|s| s.size != size) {
            let new = || ctx.create_texture(size[0], size[1]);
            self.storage = Some(Storage {
                size,
                pipeline: pipeline::build(size, self.mode).map_err(|e| invalid(&e.to_string()))?,
                color: new()?,
                smaa: if self.mode == AntiAliasing::Smaa {
                    Some(Spatial::new(
                        ctx,
                        size,
                        self.storage.as_ref().and_then(|s| s.smaa.as_ref()),
                    )?)
                } else {
                    None
                },
                history: if self.mode == AntiAliasing::Taa {
                    Some(History {
                        color: new()?,
                        depth: new()?,
                        warp: None,
                        warp_pipeline: None,
                        objects: new()?,
                        prior_objects: new()?,
                        motion: motion::Motion::default(),
                        frame: 0,
                    })
                } else {
                    None
                },
            });
        }
        let Some(h) = self.storage.as_ref().and_then(|s| s.history.as_ref()) else {
            return Ok(camera);
        };
        // Centered eight-point Halton(2,3) cycle in pixel space.
        let i = h.frame as usize % 8;
        let x = [0., -0.25, 0.25, -0.375, 0.125, -0.125, 0.375, -0.4375][i] + 0.054_687_5;
        let y = [
            -1.,
            1.,
            -7. / 3.,
            -1. / 3.,
            5. / 3.,
            -5. / 3.,
            1. / 3.,
            7. / 3.,
        ][i] / 6.;
        if let Some(h) = self.storage.as_mut().and_then(|s| s.history.as_mut()) {
            h.warp = None;
        }
        self.camera = camera;
        self.jitter = [x, -y, 0., 0.];
        Ok(Mat4::from_translation(Vec3::new(
            2. * x / size[0] as f32,
            2. * y / size[1] as f32,
            0.,
        )) * camera)
    }
    pub(super) fn set_warp(&mut self, map: Option<NativeTexture>) -> Result<(), NativeError> {
        if let Some(s) = self.storage.as_mut()
            && let Some(hist) = &mut s.history
        {
            if map.is_some() && hist.warp_pipeline.is_none() {
                hist.warp_pipeline = Some(
                    pipeline::build_with_warp(s.size, self.mode, true)
                        .map_err(|e| invalid(&e.to_string()))?,
                );
            }
            hist.warp = map;
        }
        Ok(())
    }
    pub(super) fn prepare_motion(
        &mut self,
        instances: impl IntoIterator<Item = (u64, Mat4)>,
    ) -> Result<Option<NativeTexture>, NativeError> {
        let Some(h) = self.storage.as_mut().and_then(|s| s.history.as_mut()) else {
            return Ok(None);
        };
        h.motion.prepare(self.camera, instances)?;
        Ok(Some(h.objects.clone()))
    }
    pub(super) fn destination<'a>(&'a self, target: &'a NativeTexture) -> &'a NativeTexture {
        self.storage.as_ref().map_or(target, |s| &s.color)
    }
    pub(super) fn record(
        &self,
        batch: &mut NativeShaderBatch,
        color: NativeShaderResource,
        depth: NativeShaderResource,
        output: &NativeTexture,
    ) -> Result<(), NativeError> {
        let Some(s) = &self.storage else {
            return Ok(());
        };
        let [w, h] = s.size;
        let params = Params {
            jitter: [
                self.jitter[0],
                self.jitter[1],
                if s.history.as_ref().is_some_and(|h| h.warp.is_some()) {
                    1.
                } else {
                    0.
                },
                0.,
            ],
            extent: [
                w,
                h,
                self.mode as u32,
                s.history.as_ref().map_or(0, |h| h.frame.min(8)),
            ],
        };
        let config = batch.buffer(bytemuck::bytes_of(&params).to_vec())?;
        let out = batch.import_texture(output)?;
        if let Some(hist) = &s.history {
            let prior = batch.import_texture(&hist.color)?;
            let prior_z = batch.import_texture(&hist.depth)?;
            let objects = batch.import_texture(&hist.objects)?;
            let prior_ids = batch.import_texture(&hist.prior_objects)?;
            let motion = batch.buffer(bytemuck::cast_slice(&hist.motion.table).to_vec())?;
            let (pipeline, warp) = if let Some(tex) = &hist.warp {
                (
                    hist.warp_pipeline
                        .as_ref()
                        .ok_or_else(|| invalid("missing motion pipeline"))?,
                    batch.import_texture(tex)?,
                )
            } else {
                (&s.pipeline, objects)
            };
            batch.record(
                pipeline,
                &[
                    config, color, depth, prior, prior_z, objects, prior_ids, motion, out, warp,
                ],
            )?;
            for (from, to) in [(out, prior), (depth, prior_z), (objects, prior_ids)] {
                batch
                    .batch
                    .copy_texture(TextureCopy {
                        source: from.0,
                        destination: to.0,
                        source_origin: [0; 3],
                        destination_origin: [0; 3],
                        extent: [w, h, 1],
                    })
                    .map_err(NativeError::Recording)?;
            }
        } else if let Some(spatial) = &s.smaa {
            let edges = batch.import_texture(&spatial.edges)?;
            let lookup = batch.import_texture(&spatial.lookup)?;
            let weights = batch.import_texture(&spatial.weights)?;
            batch.record(&s.pipeline, &[config, color, edges, lookup, weights, out])?;
        } else {
            batch.record(&s.pipeline, &[config, color, out])?;
        }
        Ok(())
    }
    pub(super) fn accepted(&mut self) {
        if let Some(h) = self.storage.as_mut().and_then(|s| s.history.as_mut()) {
            h.frame = if h.frame == u32::MAX { 8 } else { h.frame + 1 };
            h.motion.commit();
        }
    }
}
