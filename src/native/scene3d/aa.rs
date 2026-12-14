//! View-local reconstruction after tone mapping and before retained UI.
//! History is updated in queue order in the same batch as the resolve.
use super::{Mat4, NativeContext, NativeError, NativeTexture, Renderer3D, Vec3, invalid};
use crate::native::runtime::compute::TextureCopy;
use crate::{NativeShaderBatch, NativeShaderResource, ShaderPipeline};
mod motion;
pub(super) use motion::Motion;
mod pipeline;
#[cfg(test)]
mod temporal_tests;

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
    stable: [f32; 4],
}

/// A static projection may accumulate *all* jitter samples, including
/// uncovered ones. Clip-space depth separates moving water from the rigging
/// above it, even when they project below the same horizon.
#[derive(Clone, Copy)]
pub(super) struct Coverage {
    pub signature: u64,
    pub plane: [f32; 4],
    pub time: f32,
}

#[derive(Default)]
pub(super) struct Post {
    pub(super) thin_geometry: bool,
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
    coverage: Option<Coverage>,
    consecutive: u32,
    same_time: u32,
}

impl Renderer3D {
    /// Preserve partial coverage of rigid wires and narrow silhouettes.
    pub fn set_thin_geometry(&mut self, enabled: bool) {
        if self.post.thin_geometry != enabled {
            self.post.thin_geometry = enabled;
            self.reset_history();
        }
    }
    /// Filter the projected specular lobe at high normal variation.
    pub fn set_specular_filter(&mut self, enabled: bool) {
        if self.specular_filter != enabled {
            self.specular_filter = enabled;
            self.reset_history();
        }
    }
    /// Select a reconstruction filter for deferred lighting. Switching modes
    /// releases old attachments and invalidates history. Defaults to off.
    pub fn set_anti_aliasing(&mut self, mode: AntiAliasing) {
        if self.post.mode != mode {
            self.post = Post {
                mode,
                thin_geometry: self.post.thin_geometry,
                ..Post::default()
            };
        }
    }

    /// Reset temporal sampling after cuts or discontinuous changes to assets and
    /// lighting. Ordinary camera motion is reprojected from world positions.
    pub fn reset_history(&mut self) {
        self.resolution.index = 0;
        if let Some(trace) = &mut self.rays {
            trace.reset();
        }
        if let Some(t) = &mut self.pbr {
            t.reset_motion();
        }
        self.post.reset_history();
    }
}
impl Post {
    pub(super) fn new() -> Self {
        Self {
            thin_geometry: true,
            ..Self::default()
        }
    }
    pub(super) fn reset_history(&mut self) {
        if let Some(h) = self.storage.as_mut().and_then(|s| s.history.as_mut()) {
            h.frame = 0;
            h.coverage = None;
            h.consecutive = 0;
            h.same_time = 0;
            h.motion = Motion::default();
        }
    }
}

impl AntiAliasing {
    /// One complete, stratified coverage cycle. Hosts that sleep when idle
    /// should schedule this many presentations after changing a TAA view.
    pub const TAA_SAMPLES: u8 = 16;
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
                        coverage: None,
                        consecutive: 0,
                        same_time: 0,
                    })
                } else {
                    None
                },
            });
        }
        let Some(h) = self.storage.as_ref().and_then(|s| s.history.as_ref()) else {
            return Ok(camera);
        };
        Ok(self.jittered(camera, size, h.frame))
    }
    /// An external temporal resolver owns accumulation and the final image.
    pub(super) fn external(&mut self, camera: Mat4, size: [u32; 2], index: u32) -> Mat4 {
        self.storage = None;
        self.jittered(camera, size, index)
    }
    fn jittered(&mut self, camera: Mat4, size: [u32; 2], index: u32) -> Mat4 {
        // Stratify both axes: no vertical or horizontal wire wider than
        // 1/16 pixel can fall between every sample in the entire cycle.
        let pattern: [[i8; 2]; AntiAliasing::TAA_SAMPLES as usize] = [
            [1, 1],
            [-5, -2],
            [5, 3],
            [-3, 2],
            [2, 5],
            [-4, -6],
            [3, -5],
            [-6, 4],
            [4, -1],
            [-2, 6],
            [0, -7],
            [7, -4],
            [-8, 0],
            [-1, -3],
            [6, 7],
            [-7, -8],
        ];
        let [x, y] = pattern[index as usize % pattern.len()]
            .map(|n| (f32::from(n) + 0.5) / pattern.len() as f32);
        if let Some(h) = self.storage.as_mut().and_then(|s| s.history.as_mut()) {
            h.warp = None;
        }
        self.camera = camera;
        self.jitter = [x, -y, 0., 0.];
        Mat4::from_translation(Vec3::new(
            2. * x / size[0] as f32,
            2. * y / size[1] as f32,
            0.,
        )) * camera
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
        coverage: Option<Coverage>,
    ) -> Result<(), NativeError> {
        let Some(s) = &self.storage else {
            return Ok(());
        };
        let [w, h] = s.size;
        let mut stable = [0., 0., 0., 1.];
        let mut response = -1.;
        if let (Some(h), Some(current)) = (&s.history, coverage)
            && let Some(previous) = h.coverage
            && current.signature == previous.signature
        {
            // After a full stationary cycle every phase has exactly one
            // vote. Continuing exponential blending would pulse thin wires.
            response = if h.consecutive >= u32::from(AntiAliasing::TAA_SAMPLES) {
                0.
            } else {
                1. / (1 + h.consecutive) as f32
            };
            if previous.time != current.time || h.same_time < h.consecutive {
                stable = current.plane;
            }
        }
        let params = Params {
            stable,
            jitter: [
                self.jitter[0],
                self.jitter[1],
                if s.history.as_ref().is_some_and(|h| h.warp.is_some()) {
                    1.
                } else {
                    0.
                },
                response,
            ],
            extent: [
                w,
                h,
                u32::from(self.thin_geometry),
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
    pub(super) fn accepted(&mut self, coverage: Option<Coverage>) {
        if let Some(h) = self.storage.as_mut().and_then(|s| s.history.as_mut()) {
            let cycle = u32::from(AntiAliasing::TAA_SAMPLES);
            h.consecutive = if coverage.map(|c| c.signature) == h.coverage.map(|c| c.signature) {
                (h.consecutive + 1).min(cycle)
            } else {
                1
            };
            h.same_time = if coverage.map(|c| c.time) == h.coverage.map(|c| c.time) {
                (h.same_time + 1).min(h.consecutive)
            } else {
                1
            };
            h.coverage = coverage;
            h.frame = if h.frame == u32::MAX {
                cycle
            } else {
                h.frame + 1
            };
            h.motion.commit();
        }
    }
}
