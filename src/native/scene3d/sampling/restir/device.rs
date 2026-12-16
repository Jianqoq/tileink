use super::super::super::invalid;
use super::super::{SamplingDevice, gpu};
use super::{
    Enhancements, Estimate, Frame, Settings,
    config::Stamp,
    packing::pack,
    pairs::{Patterns, SIDE},
    program::Stage,
};
use crate::{
    NativeError, NativeShaderBatch, NativeSubmission, NativeTexture, ShaderPipeline,
    ShaderTextureFormat as F,
};

/// Independent view. No CPU readbacks are needed to run subsequent frames.
/// Keep the returned submission alive until the consumer has been queued.
pub struct GpuRestir {
    device: SamplingDevice,
    settings: Settings,
    deltas: Option<NativeTexture>,
    views: Option<Views>,
}
struct Views {
    size: [u32; 2],
    keys: u32,
    columns: u32,
    bytes: u64,
    atlas: Vec<NativeTexture>,
    pools: Vec<NativeTexture>,
    duplicates: Option<NativeTexture>,
    prepare: ShaderPipeline,
    initial: ShaderPipeline,
    temporal: Option<ShaderPipeline>,
    spatial: Option<ShaderPipeline>,
    scores: Option<ShaderPipeline>,
    last: Option<Stamp>,
    current: usize,
    selected: usize,
}

impl GpuRestir {
    /// # Errors
    /// Invalid settings or failure to upload the reciprocal pairing pattern.
    pub fn new(device: &SamplingDevice, settings: Settings) -> Result<Self, NativeError> {
        settings.validate().map_err(|e| invalid(&e.to_string()))?;
        let deltas = pattern_texture(device, settings)?;
        Ok(Self {
            device: device.clone(),
            settings,
            deltas,
            views: None,
        })
    }
    pub const fn reset(&mut self) {
        if let Some(v) = &mut self.views {
            v.last = None;
        }
    }
    /// Logical persistent bytes, excluding staging, padding and driver allocations.
    #[must_use]
    pub fn texture_bytes(&self) -> u64 {
        let patterns = if self.deltas.is_some() {
            (SIDE * SIDE * 4) as u64 * u64::from(self.settings.spatial_passes)
        } else {
            0
        };
        patterns + self.views.as_ref().map_or(0, |v| v.bytes)
    }
    /// Top half is (key+1, confidence, UCW, origin), zero for a missing key.
    /// Bottom half is (estimated RGB, age). Valid until the next submission.
    #[must_use]
    pub fn texture(&self) -> Option<&NativeTexture> {
        let v = self.views.as_ref()?;
        v.last?;
        Some(&v.pools[v.selected])
    }
    /// # Errors
    /// Invalid frame, native resource limit, compilation or submission error.
    pub fn run(&mut self, input: &Frame) -> Result<NativeSubmission, NativeError> {
        let stamp = input
            .validate(self.settings.strategy)
            .map_err(|e| invalid(&e.to_string()))?;
        let bytes = pack(input).map_err(|e| invalid(&e.to_string()))?;
        let same = self
            .views
            .as_ref()
            .is_some_and(|v| v.size == stamp.size && v.keys == stamp.keys);
        let batch = NativeShaderBatch::new(&self.device.context);
        if let Some(v) = self.views.as_mut().filter(|_| same) {
            return v.dispatch(batch, stamp, self.settings, self.deltas.as_ref(), bytes);
        }
        let mut v = Views::new(&self.device, self.settings, stamp)?;
        let result = v.dispatch(batch, stamp, self.settings, self.deltas.as_ref(), bytes)?;
        self.views = Some(v);
        Ok(result)
    }
    /// Diagnostic readback only.
    /// # Errors
    /// No submitted frame or transfer failed.
    pub fn read(&self) -> Result<Vec<Estimate>, NativeError> {
        let image = self
            .texture()
            .ok_or_else(|| invalid("empty ReSTIR history"))?;
        let values = gpu::read(&self.device, image)?;
        let scores = self
            .views
            .as_ref()
            .and_then(|v| v.duplicates.as_ref())
            .map(|d| gpu::read(&self.device, d))
            .transpose()?;
        let (records, colors) = values.split_at(values.len() / 2);
        Ok(records
            .iter()
            .zip(colors)
            .enumerate()
            .map(|(i, (r, c))| Estimate {
                key: (r[0] as u32).checked_sub(1),
                confidence: r[1],
                weight: r[2],
                origin: r[3] as u32,
                rgb: [c[0], c[1], c[2]],
                age: c[3] as u32,
                duplication: scores.as_ref().map_or(0., |d| d[i][0]),
            })
            .collect())
    }
}

impl Views {
    fn new(device: &SamplingDevice, s: Settings, stamp: Stamp) -> Result<Self, NativeError> {
        let size = stamp.size;
        let [w, h] = size;
        let ctx = &device.context;
        let limit = ctx.capabilities().max_texture_dimension;
        let planes = 2 + 2 * stamp.keys;
        if w > limit || h > limit / 2 {
            return Err(invalid("ReSTIR grid too large"));
        }
        let cols = planes.div_ceil(limit / h);
        if cols > limit / w {
            return Err(invalid("ReSTIR key atlas too large"));
        }
        let rows = planes.div_ceil(cols);
        let history = s.history_limit > 0;
        let spatial = s.spatial_passes > 0;
        let dup = s.duplication.is_some() && history;
        let na = 1 + usize::from(history);
        let np = if history { 3 } else { 1 + usize::from(spatial) };
        let tex = |extent| ctx.create_texture_format(extent, 1, false, F::Rgba32Float);
        let atlas = std::iter::repeat_with(|| tex([w * cols, h * rows]))
            .take(na)
            .collect::<Result<_, _>>()?;
        let pools = std::iter::repeat_with(|| tex([w, h * 2]))
            .take(np)
            .collect::<Result<_, _>>()?;
        let bytes = 16
            * u64::from(w)
            * u64::from(h)
            * (u64::from(cols * rows) * na as u64 + 2 * np as u64 + u64::from(dup));
        Ok(Self {
            size,
            keys: stamp.keys,
            columns: cols,
            bytes,
            atlas,
            pools,
            duplicates: dup.then(|| tex(size)).transpose()?,
            prepare: Stage::Prepare.build(size)?,
            initial: Stage::Initial.build(size)?,
            temporal: history
                .then(|| Stage::Temporal(dup).build(size))
                .transpose()?,
            spatial: spatial
                .then(|| Stage::Spatial(s.uses(Enhancements::PAIRS)).build(size))
                .transpose()?,
            scores: dup.then(|| Stage::Duplication.build(size)).transpose()?,
            last: None,
            current: 0,
            selected: 0,
        })
    }

    fn dispatch(
        &mut self,
        mut batch: NativeShaderBatch,
        stamp: Stamp,
        s: Settings,
        pattern: Option<&NativeTexture>,
        bytes: Vec<u8>,
    ) -> Result<NativeSubmission, NativeError> {
        let temporal = self
            .temporal
            .as_ref()
            .filter(|_| self.last.is_some_and(|x| stamp.follows(x)));
        let params = |round: u32| uniform(s, stamp, round, [self.columns, 0, 0, 0]);
        let raw = batch.buffer(bytes)?;
        let cfg = batch.buffer(params(0))?;
        let current = (self.current + 1) % self.atlas.len();
        let atlas = batch.overwrite_texture(&self.atlas[current])?;
        batch.record(&self.prepare, &[cfg, raw, atlas])?;
        let n = self.pools.len();
        let start = (self.selected + 1) % n;
        let a = batch.overwrite_texture(&self.pools[start])?;
        batch.record(&self.initial, &[cfg, raw, atlas, a])?;
        let dup = self
            .duplicates
            .as_ref()
            .map(|d| {
                if temporal.is_some() {
                    batch.import_texture(d)
                } else {
                    batch.overwrite_texture(d)
                }
            })
            .transpose()?;
        let mut selected = start;
        let mut src = if let Some(kernel) = temporal {
            let previous = batch.import_texture(&self.atlas[self.current])?;
            let prior = batch.import_texture(&self.pools[self.selected])?;
            // Without spatial passes temporal output still needs a third image.
            selected = (start + 1) % n;
            let dst = batch.overwrite_texture(&self.pools[selected])?;
            let mut args = vec![cfg, raw, atlas, a, previous, prior];
            args.extend(dup);
            args.push(dst);
            batch.record(kernel, &args)?;
            dst
        } else {
            a
        };
        if let Some(kernel) = &self.spatial {
            let mask = pattern.map(|p| batch.import_texture(p)).transpose()?;
            let other = (start + 1) % n;
            let b = if selected == other {
                src
            } else {
                batch.overwrite_texture(&self.pools[other])?
            };
            for round in 0..s.spatial_passes {
                let uniform = if round == 0 {
                    cfg
                } else {
                    batch.buffer(params(round))?
                };
                selected = if selected == start { other } else { start };
                let dst = if selected == start { a } else { b };
                let mut args = vec![uniform, atlas, src];
                args.extend(mask);
                args.push(dst);
                batch.record(kernel, &args)?;
                src = dst;
            }
        }
        if let (Some(kernel), Some(out)) = (&self.scores, dup) {
            batch.record(kernel, &[cfg, src, out])?;
        }
        let job = batch.submit()?;
        self.selected = selected;
        self.current = current;
        self.last = Some(stamp);
        Ok(job)
    }
}

pub(super) fn pattern_texture(
    device: &SamplingDevice,
    s: Settings,
) -> Result<Option<NativeTexture>, NativeError> {
    let pairs = Patterns::new(s);
    if pairs.0.is_empty() {
        return Ok(None);
    }
    let tex = device
        .context
        .create_texture(SIDE as u32, SIDE as u32 * s.spatial_passes)?;
    let _upload = tex.upload_rgba8(bytemuck::cast_slice(&pairs.0).to_vec())?;
    Ok(Some(tex))
}

pub(super) fn uniform(s: Settings, stamp: Stamp, round: u32, layout: [u32; 4]) -> Vec<u8> {
    let [w, h] = stamp.size;
    let fields = [
        [w, h, stamp.keys, stamp.frame],
        [s.seed, s.strategy as u32, round, s.history_limit],
        [
            s.min_roughness,
            s.min_distance,
            s.footprint_scale,
            s.defensive,
        ]
        .map(f32::to_bits),
        [
            s.gate.relative_depth,
            s.gate.min_cosine,
            s.duplication.unwrap_or(0.),
            s.radius,
        ]
        .map(f32::to_bits),
        layout,
        [
            Enhancements::FOOTPRINTS,
            Enhancements::FORCE_NEE,
            Enhancements::ALTERNATE,
            Enhancements::MARGINALIZE,
        ]
        .map(|flag| u32::from(s.uses(flag))),
    ];
    bytemuck::cast_slice(&fields).to_vec()
}
