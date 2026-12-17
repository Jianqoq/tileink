//! Persistent, sparse `ReSTIR`. Uploads only small uniform blocks per frame.
//! The receiver image (including any transport payload) must remain intact
//! until the next frame has been submitted. Alternate images for animation.
use super::super::scene::QueryView;
use super::super::{super::invalid, SamplingDevice, gpu, resident::texture};
use super::{
    Enhancements, Estimate, Settings,
    config::Stamp,
    device::{pattern_texture, uniform},
    program::Stage,
    transport::{DrawBudget, Operation},
};
use crate::{
    NativeError, NativeShaderBatch, NativeSubmission, NativeTexture, ShaderPipeline,
    ShaderTextureFormat as F,
};
type Result<T> = std::result::Result<T, NativeError>;

#[derive(Clone, Copy)]
pub struct Inputs<'a, T = &'a NativeTexture> {
    pub number: u32,
    pub generation: u32,
    /// Stacked RGBA32F planes of normal/depth, split surface ID, motion
    /// (XY primary and ZW alternate), then application-defined data.
    pub receivers: &'a NativeTexture,
    /// A power-of-two tile bank, or a query scene for on-device key generation.
    pub proposals: T,
    /// Number of draws or a hard limit when using an allocation map.
    pub draws: u32,
    /// Number of proxy tests per draw, including zero contributions.
    pub candidates: u32,
    pub allocation: Option<&'a NativeTexture>,
}

enum Source<'a> {
    Tiles(&'a NativeTexture),
    Scene(&'a QueryView),
}
impl<'a> From<&'a NativeTexture> for Source<'a> {
    fn from(t: &'a NativeTexture) -> Self {
        Self::Tiles(t)
    }
}
impl<'a> From<&'a QueryView> for Source<'a> {
    fn from(t: &'a QueryView) -> Self {
        Self::Scene(t)
    }
}

pub struct GpuSparse {
    descriptors: super::super::scene::Layout,
    snapshot: Option<std::rc::Weak<()>>,
    device: SamplingDevice,
    size: [u32; 2],
    settings: Settings,
    callbacks: String,
    geometry_segments: u8,
    generate: [Option<ShaderPipeline>; 3],
    temporal: Option<ShaderPipeline>,
    spatial: Option<ShaderPipeline>,
    score: Option<ShaderPipeline>,
    pattern: Option<NativeTexture>,
    duplicates: Option<NativeTexture>,
    pools: Vec<NativeTexture>,
    // In geometry mode temporal reuse only needs the new key, weight and
    // exact endpoint. The final RGB/age plane lives in the public pools.
    seeds: Option<NativeTexture>,
    selected: usize,
    last: Option<(Stamp, Option<NativeTexture>)>,
}

impl GpuSparse {
    /// Supply shared shader definitions for `ti_propose`, `ti_trace` and
    /// `ti_evaluate`. See docs/native/sampling.md for their contracts.
    /// # Errors
    /// Rejects invalid extent, settings, resource allocation or kernel.
    pub fn new(d: &SamplingDevice, size: [u32; 2], s: Settings, callbacks: &str) -> Result<Self> {
        Self::build(
            d,
            size,
            s,
            callbacks,
            super::super::scene::Layout::default(),
            0,
        )
    }
    /// Inline hardware query transport. Callbacks receive a fresh uniform
    /// 32-bit key per candidate and may use the bound triangle query helpers.
    /// # Errors
    /// Device must support inline queries. Kernel and resource errors propagate.
    pub fn new_scene(
        d: &SamplingDevice,
        size: [u32; 2],
        s: Settings,
        callbacks: &str,
    ) -> Result<Self> {
        Self::scene(d, size, s, callbacks, 0)
    }
    pub(in super::super) fn scene(
        d: &SamplingDevice,
        size: [u32; 2],
        s: Settings,
        callbacks: &str,
        geometry_segments: u8,
    ) -> Result<Self> {
        if !d.supports_ray_queries() {
            return Err(invalid("inline ray queries unavailable"));
        }
        Self::build(
            d,
            size,
            s,
            callbacks,
            super::super::scene::Layout {
                meshes: 2,
                ..Default::default()
            },
            geometry_segments,
        )
    }
    fn build(
        d: &SamplingDevice,
        size: [u32; 2],
        s: Settings,
        callbacks: &str,
        descriptors: super::super::scene::Layout,
        geometry_segments: u8,
    ) -> Result<Self> {
        s.validate().map_err(|e| invalid(&e.to_string()))?;
        let [w, h] = size;
        let limit = d.context.capabilities().max_texture_dimension;
        // Built-in paths have scalar visibility, unit Jacobian and one
        // terminal anchor. Zero segments denotes a general callback.
        let planes = if geometry_segments > 0 { 3 } else { 4 };
        if size.contains(&0)
            || w > limit
            || h > limit / planes
            || w.checked_mul(h).is_none_or(|x| x > 1 << 24)
            || callbacks.trim().is_empty()
        {
            return Err(invalid("invalid sparse grid or missing transport"));
        }
        let history = s.history_limit > 0;
        let dup = history && s.duplication.is_some();
        let spatial = s.spatial_passes > 0;
        let compact = history && geometry_segments > 0;
        let count = if history {
            3 - usize::from(compact)
        } else {
            1 + usize::from(spatial)
        };
        let mut result = Self {
            descriptors,
            snapshot: None,
            device: d.clone(),
            size,
            settings: s,
            callbacks: callbacks.to_owned(),
            geometry_segments,
            generate: Default::default(),
            temporal: None,
            spatial: None,
            score: dup.then(|| Stage::Duplication.build(size)).transpose()?,
            pattern: pattern_texture(d, s)?,
            duplicates: dup.then(|| texture(d, size)).transpose()?,
            pools: std::iter::repeat_with(|| texture(d, [w, h * planes]))
                .take(count)
                .collect::<Result<_>>()?,
            seeds: compact.then(|| texture(d, [w, h * 2])).transpose()?,
            selected: 0,
            last: None,
        };
        result.prepare_reuse(descriptors)?;
        Ok(result)
    }
    fn prepare_reuse(&mut self, descriptors: super::super::scene::Layout) -> Result<()> {
        let s = self.settings;
        let build = |op: Operation| {
            op.build(
                self.size,
                &self.callbacks,
                s.compact_replay,
                descriptors,
                self.geometry_segments,
            )
        };
        let temporal = (s.history_limit > 0)
            .then(|| build(Operation::History(self.duplicates.is_some())))
            .transpose()?;
        let spatial = (s.spatial_passes > 0)
            .then(|| build(Operation::Neighbor(s.uses(Enhancements::PAIRS))))
            .transpose()?;
        self.temporal = temporal;
        self.spatial = spatial;
        self.generate = Default::default();
        self.descriptors = descriptors;
        Ok(())
    }
    pub(in crate::native::scene3d::sampling) const fn rotates_reservoirs(&self) -> bool {
        self.pools.len() > 1
    }
    pub fn reset(&mut self) {
        self.last = None;
    }
    /// Three stacked planes for built-in paths, four for custom callbacks.
    /// The second holds estimated RGB and age.
    #[must_use]
    pub fn texture(&self) -> Option<&NativeTexture> {
        self.last.as_ref().map(|_| &self.pools[self.selected])
    }
    /// Logical persistent bytes excluding caller-owned input images.
    #[must_use]
    pub fn texture_bytes(&self) -> u64 {
        let [w, h] = self.size;
        let masks = self
            .pattern
            .as_ref()
            .map_or(0, |m| u64::from(m.size().0) * u64::from(m.size().1) * 4);
        u64::from(w)
            * u64::from(h)
            * (if self.geometry_segments > 0 { 48 } else { 64 } * self.pools.len() as u64
                + 32 * u64::from(self.seeds.is_some())
                + 16 * u64::from(self.duplicates.is_some()))
            + masks
    }

    /// # Errors
    /// Incompatible input shapes or failure to compile or submit native work.
    pub fn run(&mut self, f: Inputs<'_>) -> Result<NativeSubmission> {
        self.dispatch(f, None)
    }

    /// Dispatch a scene kernel. Replacing the scene snapshot discards its history.
    /// # Errors
    /// Input shape, device ownership or shader submission failed.
    pub fn run_scene(&mut self, f: Inputs<'_, &QueryView>) -> Result<NativeSubmission> {
        self.dispatch(f, None)
    }

    pub(in crate::native::scene3d::sampling) fn run_camera(
        &mut self,
        f: Inputs<'_, &QueryView>,
        frame: super::super::scene::visibility::Recorded,
    ) -> Result<NativeSubmission> {
        self.dispatch(f, Some(frame))
    }

    fn dispatch<'a>(
        &mut self,
        f: Inputs<'a, impl Into<Source<'a>>>,
        primary: Option<super::super::scene::visibility::Recorded>,
    ) -> Result<NativeSubmission> {
        let [w, h] = self.size;
        let (tiles, scene) = match f.proposals.into() {
            Source::Tiles(t) if self.descriptors.meshes == 0 => (Some(t), None),
            Source::Scene(q) if self.descriptors.meshes != 0 => (None, Some(q)),
            _ => return Err(invalid("proposal source does not match sampling kernel")),
        };
        if let Some(q) = scene
            && !self.descriptors.supports(q.descriptors())
        {
            self.prepare_reuse(q.descriptors())?;
        }
        let (cols, rows) = tiles.map_or((1, 1), NativeTexture::size);
        let snapshot = scene.map(|q| std::rc::Rc::downgrade(&q.identity));
        // Only built-in camera transport can validate a previous path against
        // an edited scene. Custom callbacks keep strict snapshot identity.
        let adjacent = primary.is_some()
            && scene
                .and_then(|q| q.parent.as_ref())
                .zip(self.snapshot.as_ref())
                .is_some_and(|(a, b)| a.ptr_eq(b));
        let same_scene = match (&snapshot, &self.snapshot) {
            (Some(a), Some(b)) => adjacent || a.ptr_eq(b),
            (None, None) => true,
            _ => false,
        };
        if f.receivers.size().0 != w
            || f.receivers.size().1 < h * 3
            || f.receivers.format != F::Rgba32Float
            || !cols.is_power_of_two()
            || !rows.is_power_of_two()
            || tiles.is_some_and(|t| t.format != F::Rgba32Float)
            || f.allocation.is_some_and(|v| {
                let quad = primary.is_some() && v.size() == (w.div_ceil(2), h.div_ceil(2));
                (!quad && v.size() != (w, h)) || v.format != F::Rgba32Float
            })
            || f.draws == 0
            || f.candidates == 0
            || f.draws.checked_mul(f.candidates).is_none_or(|v| v > 65536)
        {
            return Err(invalid("invalid GPU receiver field, bank or budget"));
        }
        let current = Stamp {
            size: self.size,
            keys: 0,
            frame: f.number,
            generation: f.generation,
        };
        let feedback = primary.as_ref().and_then(|frame| frame.feedback);
        let (mut b, resources, receivers) = if let Some(frame) = primary {
            (frame.batch, frame.resources, frame.hits)
        } else {
            let mut b = NativeShaderBatch::new(&self.device.context);
            let resources = scene
                .map(|s| s.bind(&mut b))
                .transpose()?
                .unwrap_or_default();
            let receivers = b.import_texture(f.receivers)?;
            (b, resources, receivers)
        };
        let resources = resources.as_slice();
        let s = self.settings;
        // Hardware paths have no tile bank. Encode how temporal eligibility
        // is checked in the unused bank-height word of the uniform.
        let history = if !adjacent {
            rows
        } else if scene.is_some_and(QueryView::resident_motion) {
            3
        } else {
            2
        };
        let old = self
            .last
            .as_ref()
            .filter(|(stamp, _)| same_scene && current.follows(*stamp) && self.temporal.is_some());
        // The built-in generator's scalar result and age zero can be
        // recovered exactly. Only a guaranteed temporal consumer may
        // bypass the public RGB plane. A reset must initialize all planes.
        let bank_width = if self.geometry_segments != 0 && matches!(old, Some((_, Some(_)))) {
            0
        } else {
            cols
        };
        let domain = scene
            .filter(|_| self.geometry_segments != 0)
            .map(QueryView::anchor_domain);
        let params = |round| {
            let mut data = uniform(
                s,
                Stamp {
                    keys: f.draws,
                    ..current
                },
                round,
                [1, bank_width, history, f.candidates],
            );
            if let Some(bounds) = domain {
                data.extend_from_slice(bytemuck::bytes_of(&bounds));
            }
            data
        };
        let cfg = b.buffer(params(0))?;
        let start = (self.selected + 1) % self.pools.len();
        let seeds = self.seeds.as_ref().filter(|_| bank_width == 0);
        let a = b.overwrite_texture(seeds.unwrap_or(&self.pools[start]))?;
        let mut args = vec![cfg, receivers];
        if let Some(t) = tiles {
            args.push(b.import_texture(t)?);
        }
        let budget = if let Some(bindings) = feedback {
            args.extend(bindings);
            DrawBudget::Feedback
        } else if let Some(m) = f.allocation {
            args.push(b.import_texture(m)?);
            DrawBudget::Image
        } else {
            DrawBudget::Fixed
        };
        args.extend_from_slice(resources);
        args.push(a);
        let init = &mut self.generate[budget as usize];
        if init.is_none() {
            *init = Some(Operation::Generate(budget).build(
                self.size,
                &self.callbacks,
                s.compact_replay,
                self.descriptors,
                self.geometry_segments,
            )?);
        }
        b.record(
            init.as_ref()
                .ok_or_else(|| invalid("missing sparse pipeline"))?,
            &args,
        )?;
        if self.last.is_none()
            && let (Some(view), Some(kernel)) = (scene, &self.temporal)
        {
            b.prewarm(kernel, view.partition_count() != 0);
        }

        let dup = self
            .duplicates
            .as_ref()
            .map(|d| {
                if old.is_some() {
                    b.import_texture(d)
                } else {
                    b.overwrite_texture(d)
                }
            })
            .transpose()?;
        let other = (start + 1) % self.pools.len();
        let mut selected = start;
        let mut src = a;
        let mut alternate = None;
        if let (Some((_, Some(previous))), Some(k)) = (old, &self.temporal) {
            let prev = b.import_texture(previous)?;
            let old_pool = b.import_texture(&self.pools[self.selected])?;
            // The temporal dispatch is the last reader of the old history.
            // Rebind that same resource for spatial output only afterwards.
            selected = if seeds.is_some() { start } else { other };
            let dst = b.overwrite_texture(&self.pools[selected])?;
            alternate = Some(if seeds.is_some() { old_pool } else { a });
            let mut bindings = vec![cfg, receivers, a, prev, old_pool];
            bindings.extend(dup);
            bindings.extend_from_slice(resources);
            bindings.push(dst);
            b.record(k, &bindings)?;
            src = dst;
        }
        if let Some(k) = &self.spatial {
            let mask = self
                .pattern
                .as_ref()
                .map(|v| b.import_texture(v))
                .transpose()?;
            let mut dst = match alternate {
                Some(texture) => texture,
                None => b.overwrite_texture(&self.pools[other])?,
            };
            for i in 0..s.spatial_passes {
                let config = if i == 0 { cfg } else { b.buffer(params(i))? };
                selected = if selected == start { other } else { start };
                let mut bindings = vec![config, receivers, src];
                bindings.extend(mask);
                bindings.extend_from_slice(resources);
                bindings.push(dst);
                b.record(k, &bindings)?;
                std::mem::swap(&mut src, &mut dst);
            }
        }
        if let (Some(k), Some(output)) = (&self.score, dup) {
            b.record(k, &[cfg, src, output])?;
        }
        let job = b.submit()?;
        self.snapshot = snapshot;
        self.selected = selected;
        // A spatial-only sampler must not pin a full extra visibility buffer.
        self.last = Some((
            current,
            self.temporal.is_some().then(|| f.receivers.clone()),
        ));
        Ok(job)
    }
    /// # Errors
    /// Diagnostic readback before submission or failed transfer.
    pub fn read(&self) -> Result<Vec<Estimate>> {
        let image = self
            .texture()
            .ok_or_else(|| invalid("missing sparse output"))?;
        let data = gpu::read(&self.device, image)?;
        let scores = self
            .duplicates
            .as_ref()
            .map(|v| gpu::read(&self.device, v))
            .transpose()?;
        let n = (self.size[0] * self.size[1]) as usize;
        let signature = data.len() - n;
        Ok((0..n)
            .map(|i| {
                let r = data[i];
                let rgb = data[n + i];
                let tag = data[signature + i][1] as u32;
                // Multi-edge geometry packs 8 bits of length above 16 key
                // bits. The general and one-edge formats include a NEE bit.
                let hi = if self.geometry_segments > 1 {
                    tag & 0xffff
                } else {
                    tag >> 1
                };
                Estimate {
                    key: (r[0] as u32).checked_sub(1).map(|lo| lo | (hi << 16)),
                    confidence: r[1],
                    weight: r[2],
                    origin: r[3] as u32,
                    age: rgb[3] as u32,
                    rgb: [rgb[0], rgb[1], rgb[2]],
                    duplication: scores.as_ref().map_or(0., |v| v[i][0]),
                }
            })
            .collect())
    }
}
