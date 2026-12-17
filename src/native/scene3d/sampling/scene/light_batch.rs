//! Multiple consumers of identical draws must not advance history twice.
//! Canonicalize at configuration time. Each distinct request owns one
//! evolving history, even when the scene and `ReGIR` grid are shared.
use super::super::Sampler;
use super::{
    GpuLightSampler, GpuLights, GpuVisibility, LightDraw, LightReuse, LightSelection, QueryView,
    Result, invalid,
};
use crate::{NativeSubmission, NativeTexture};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LightRequest {
    pub selection: LightSelection,
    pub reuse: LightReuse,
    pub index: u32,
    pub mask: u8,
}

pub struct GpuLightBatch {
    slots: Vec<usize>,
    unique: Vec<(LightRequest, GpuLightSampler)>,
    ready: bool,
}
impl GpuLightBatch {
    /// Equal requests share the same result by construction. For overlapping
    /// *estimators* use a single Combined budget, not a sum of batch outputs.
    /// # Errors
    /// A sampler output cannot be allocated.
    pub fn new(primary: &GpuVisibility, requests: &[LightRequest]) -> Result<Self> {
        let mut unique = Vec::new();
        let mut slots = Vec::with_capacity(requests.len());
        for &request in requests {
            if let Some(i) = unique.iter().position(|(other, _)| *other == request) {
                slots.push(i);
            } else {
                let mut sampler = GpuLightSampler::new(primary)?;
                sampler.selection = request.selection;
                sampler.reuse = request.reuse;
                slots.push(unique.len());
                unique.push((request, sampler));
            }
        }
        Ok(Self {
            slots,
            unique,
            ready: false,
        })
    }
    #[must_use]
    pub const fn unique(&self) -> usize {
        self.unique.len()
    }

    /// Schedule unique requests in queue order. No CPU waits or readbacks.
    /// # Errors
    /// Invalid configuration, stale input or submission failure.
    pub fn run(
        &mut self,
        scene: &QueryView,
        primary: &GpuVisibility,
        lights: &GpuLights,
        sampler: Sampler,
    ) -> Result<Vec<NativeSubmission>> {
        for (req, _) in &self.unique {
            if req.index >= sampler.capacity() {
                return Err(invalid("light batch outside sample block"));
            }
            if let LightReuse::Restir(settings) = req.reuse {
                settings.validate(sampler.capacity() - req.index)?;
            }
        }
        self.ready = false;
        let mut jobs = Vec::with_capacity(self.unique.len());
        for (req, pass) in &mut self.unique {
            jobs.push(pass.run(
                scene,
                primary,
                lights,
                LightDraw {
                    sampler,
                    index: req.index,
                    mask: req.mask,
                },
            )?);
        }
        self.ready = true;
        Ok(jobs)
    }
    fn get(&self, i: usize) -> Option<&GpuLightSampler> {
        if !self.ready {
            return None;
        }
        Some(&self.unique[*self.slots.get(i)?].1)
    }
    #[must_use]
    pub fn output(&self, i: usize) -> Option<&NativeTexture> {
        self.get(i)?.output()
    }
    #[must_use]
    pub fn reservoirs(&self, i: usize) -> Option<&NativeTexture> {
        self.get(i)?.reservoirs()
    }
}
