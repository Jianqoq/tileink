//! Directional samples and adaptive history. History is camera-local, not a radiance
//! replacement. A stale proposal would increase variance, so discard it on
//! camera cuts, discontinuous scene revisions, light edits and skipped frames.
use super::super::resident;
use super::{GpuVisibility, Result, light::LightSet};
use crate::scene3d::passes::dispatch;
use crate::{NativeShaderBatch, NativeShaderResource as Res, NativeTexture, ShaderPipeline};
use std::rc::{Rc, Weak};

pub(super) struct Field<const N: usize = 2> {
    pub samples: [NativeTexture; N],
    pub hits: NativeTexture,
    stream: Weak<()>,
    lights: Weak<LightSet>,
    serial: u64,
}
/// A direction bin owns one spatial key. A collision replaces a proposal,
/// never radiance. Store history separately from transient atomic winners.
pub(super) struct World {
    pub frames: Field<1>,
    // Coarse, fine, and one writable half-map. The untouched bank
    // remains resident. No sampling pass aliases a map being trained.
    tables: [NativeTexture; 3],
    bank: usize,
    both_valid: bool,
    reset: ShaderPipeline,
    elect: ShaderPipeline,
    resolve: ShaderPipeline,
    size: [u32; 2],
}
impl World {
    pub fn new(primary: &GpuVisibility) -> Result<Self> {
        let (d, size) = primary.extent();
        let [w, h] = size;
        w.checked_mul(h)
            .and_then(|n| n.checked_mul(16))
            .ok_or_else(|| super::invalid("guide table overflow"))?;
        let bank_size = [w, h.div_ceil(2)];
        let table = || resident::texture(d, [w, 2 * bank_size[1]]);
        Ok(Self {
            frames: Field::from_samples(primary, [resident::texture(d, size)?]),
            tables: [table()?, table()?, table()?],
            bank: 0,
            both_valid: false,
            size,
            reset: crate::scene3d::passes::buffers::clear_buckets(bank_size)?,
            elect: resident::build(
                size,
                &["guide_in", "guide_hits", "guide_slots"],
                include_str!("../../../../shaders/sampling/scene/world_key.hlsli"),
                "",
                include_str!("../../../../shaders/sampling/scene/world_elect.hlsli"),
            )?,
            resolve: resident::build(
                bank_size,
                &["guide_slots", "guide_in", "guide_hits", "prior_table"],
                include_str!("../../../../shaders/sampling/scene/world_key.hlsli"),
                "",
                include_str!("../../../../shaders/sampling/scene/world_resolve.hlsli"),
            )?,
        })
    }
    pub fn bind(
        &self,
        b: &mut NativeShaderBatch,
        first: bool,
        valid: bool,
        frame: u32,
        sky: Res,
        hits: Res,
    ) -> Result<[Res; 3]> {
        let bank = self.update_bank(valid);
        let [directions] = &self.frames.samples;
        let untouched = if valid {
            b.import_texture(&self.tables[1 - bank])?
        } else {
            sky
        };
        let ordered = |next, trained| {
            if bank == 0 {
                [next, trained, untouched]
            } else {
                [next, untouched, trained]
            }
        };
        if !first {
            return Ok(ordered(
                b.import_texture(directions)?,
                b.import_texture(&self.tables[2])?,
            ));
        }
        // Election and reduction finish reading the old directions before
        // transport writes sample zero. Reuse the same allocation; bind
        // the table being rebuilt as the election kernel's scratch output.
        let next = if valid {
            b.import_texture(directions)?
        } else {
            b.overwrite_texture(directions)?
        };
        let prev = if valid { next } else { sky };
        let surfaces = if valid {
            b.import_texture(&self.frames.hits)?
        } else {
            hits
        };
        let mut cfg = resident::params(self.size);
        cfg[0][2] = u32::from(valid);
        cfg[0][3] = frame;
        cfg[1][0] = bank as u32;
        cfg[1][1] = u32::from(valid && self.both_valid);
        let params = b.buffer(bytemuck::bytes_of(&cfg).to_vec())?;
        let slots =
            super::paths::scratch(b, (self.size[0] * self.size[1].div_ceil(2) * 16) as usize)?;
        // After a cut, the active bank is cleared on the first submission.
        // The other bank must ignore all pre-cut contents on the next.
        let old = if valid && self.both_valid {
            b.import_texture(&self.tables[bank])?
        } else {
            sky
        };
        let map = b.overwrite_texture(&self.tables[2])?;
        dispatch(b, &self.reset, &[slots])?;
        dispatch(b, &self.elect, &[params, prev, surfaces, slots, map])?;
        dispatch(b, &self.resolve, &[params, slots, prev, surfaces, old, map])?;
        Ok(ordered(next, map))
    }
    // A cut clears the fine bank first. The first trainable frame then
    // updates coarse cells regardless of how many warm-up frames ran.
    const fn update_bank(&self, valid: bool) -> usize {
        if valid { self.bank } else { 1 }
    }

    pub fn publish(&mut self, primary: &GpuVisibility, lights: &Rc<LightSet>) {
        let valid = self.frames.valid(primary, lights);
        let bank = self.update_bank(valid);
        self.both_valid = valid;
        self.frames.publish(Some(primary), lights);
        self.tables.swap(bank, 2);
        self.bank = 1 - bank;
    }
}
impl Field {
    pub fn new(primary: &GpuVisibility) -> Result<Self> {
        let (device, size) = primary.extent();
        let make = || super::super::resident::texture(device, size);
        Ok(Self::from_samples(primary, [make()?, make()?]))
    }
}
impl<const N: usize> Field<N> {
    fn from_samples(primary: &GpuVisibility, samples: [NativeTexture; N]) -> Self {
        Self {
            samples,
            hits: primary.hits().clone(),
            stream: Weak::new(),
            lights: Weak::new(),
            serial: 0,
        }
    }
    pub fn valid(&self, primary: &GpuVisibility, lights: &Rc<LightSet>) -> bool {
        self.stream.ptr_eq(&Rc::downgrade(&primary.stream))
            && self.serial.wrapping_add(1) == primary.serial
            && self.lights.ptr_eq(&Rc::downgrade(lights))
    }
    pub fn publish(&mut self, primary: Option<&GpuVisibility>, lights: &Rc<LightSet>) {
        // External hits have no native stream identity. Keep the current
        // statistics readable without pairing them with unrelated surfaces.
        let Some(primary) = primary else {
            self.stream = Weak::new();
            return;
        };
        self.hits = primary.hits().clone();
        self.serial = primary.serial;
        self.stream = Rc::downgrade(&primary.stream);
        self.lights = Rc::downgrade(lights);
    }
}
