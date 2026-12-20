//! Identical requests share a draw and its GPU output within a batch.
use super::super::Sampler;
use super::{
    GpuLightSampler, GpuLights, GpuVisibility, LightDraw, LightSelection, QueryView, Result,
    invalid,
};
use crate::{NativeSubmission, NativeTexture};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LightRequest {
    pub selection: LightSelection,
    pub index: u32,
    pub mask: u8,
}

pub struct GpuLightBatch {
    slots: Vec<usize>,
    unique: Vec<(LightRequest, GpuLightSampler)>,
    ready: bool,
}
impl GpuLightBatch {
    /// Equal requests share the same result by construction.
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
}
