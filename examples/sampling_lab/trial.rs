use super::{ORIGIN, Result};
use tileink::{NativeSubmission, scene3d::sampling::*};

pub struct Trial {
    sampler: Sampler,
    n: u32,
    budget: Option<[GpuBudget; 2]>,
}

impl Trial {
    pub fn new(
        device: &SamplingDevice,
        size: [u32; 2],
        seq: Sequence,
        n: u32,
        adaptive: bool,
    ) -> Result<Self> {
        let mut budget = None;
        let allocation = if adaptive {
            budget = Some([GpuBudget::new(device, size)?, GpuBudget::new(device, size)?]);
            Allocation::Adaptive(Adaptive {
                target: n,
                ..Adaptive::default()
            })
        } else {
            Allocation::Fixed(n)
        };
        let plan = SamplingPlan::new(31, Sequences::uniform(seq), allocation)?;
        Ok(Self {
            sampler: plan.frame(0),
            n,
            budget,
        })
    }

    pub fn step(
        &mut self,
        grid: &mut SampleGrid,
        frame: u32,
        dx: u32,
    ) -> Result<(Option<NativeSubmission>, NativeSubmission)> {
        let s = self.sampler.frame(frame);
        let offset = frame * dx;
        let probe = Probe::Integrate {
            count: self.n,
            offset,
        };
        if let Some([current, old]) = &mut self.budget {
            let settings = Adaptive {
                target: self.n,
                ..Adaptive::default()
            };
            let alloc = if frame == 0 {
                // A separate pilot is charged only on a cold start.
                let _pilot = grid.run(s.frame(u32::MAX), ORIGIN, probe)?;
                current.allocate(settings, grid.texture())?
            } else {
                current.reproject(
                    settings,
                    grid.texture(),
                    old,
                    Motion::Translation([-(dx as f32), 0.]),
                )?
            };
            let job = grid.run_allocated(s, ORIGIN, offset, current)?;
            std::mem::swap(current, old);
            Ok((Some(alloc), job))
        } else {
            Ok((None, grid.run(s, ORIGIN, probe)?))
        }
    }
}
