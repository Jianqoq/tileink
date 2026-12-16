//! GPU cost feedback uses the previous submission. Sampling never allocates
//! based on the outcome of a draw from the frame being estimated.
use super::super::resident::{build, params, texture};
use super::{CameraFrame, GpuVisibility, QueryView, Result, invalid, visibility::Recorded};
use crate::native::runtime::buffer::Buffer;
use crate::{NativeError, NativeShaderResource as Res, NativeTexture, ShaderPipeline};
use std::rc::{Rc, Weak};

pub(super) struct Budget {
    min: u32,
    target: f32,
    ticks: Buffer,
    tick: (f32, u32),
    kernel: ShaderPipeline,
    states: [NativeTexture; 2],
    current: usize,
    last: Option<(Weak<()>, u32, u32)>,
}
impl Budget {
    pub fn new(pass: &GpuVisibility, min: u32, target: f32) -> Result<Self> {
        if !(1..=65536).contains(&min) || !target.is_normal() || target <= 0. {
            return Err(invalid("invalid adaptive limits"));
        }
        let (d, size) = pass.extent();
        let adapter = &d.context.adapter;
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        let tick = adapter.timer().map_err(NativeError::Recording)?.tick_info();
        #[cfg(feature = "metal")]
        let tick = (0., 0);
        let kernel = build(
            size,
            &[
                "raw_data",
                "objects",
                "receivers",
                "past",
                "sampled",
                "moments",
            ],
            "",
            "",
            include_str!("../../../../shaders/sampling/scene/feedback.hlsli"),
        )?;
        Ok(Self {
            min,
            target,
            ticks: Buffer::new(adapter, 16).map_err(NativeError::Recording)?,
            tick,
            kernel,
            states: [texture(d, size)?, texture(d, size)?],
            current: 0,
            last: None,
        })
    }
    pub fn output(&self) -> Option<&NativeTexture> {
        self.last.as_ref().map(|_| &self.states[self.current])
    }
    pub fn record(
        &self,
        frame: &mut Recorded,
        scene: &QueryView,
        f: CameraFrame<'_>,
        old: Option<&NativeTexture>,
        pool: Option<&NativeTexture>,
    ) -> Result<&NativeTexture> {
        if self.min > f.draws {
            return Err(invalid("adaptive floor exceeds frame ceiling"));
        }
        let b = &mut frame.batch;
        let init = [(0, &[0u8; 16][..])];
        let ticks = b
            .batch
            .import_buffer(&self.ticks, if self.last.is_none() { &init } else { &[] })
            .map_err(NativeError::Recording)?;
        b.batch.clock_output = Some(ticks);
        let same = self.last.as_ref().is_some_and(|(id, n, g)| {
            *g == f.generation
                && n.wrapping_add(1) == f.number
                && (id.ptr_eq(&Rc::downgrade(&scene.identity))
                    || scene.parent.as_ref().is_some_and(|p| p.ptr_eq(id)))
        });
        let mut cfg = params(self.states[0].size().into());
        cfg[0][2] = self.min;
        cfg[0][3] = f.draws;
        cfg[1] = [
            self.target.to_bits(),
            self.tick.0.to_bits(),
            self.tick.1,
            u32::from(same),
        ];
        cfg[3] = [0.05f32.to_bits(), 0.85f32.to_bits(), 0, 0];
        cfg[4] = [1, u32::from(scene.resident_motion()), 0, 0];
        let (prev, reservoir, moments) = match (old, pool, self.output()) {
            (Some(t), Some(p), Some(s)) => (
                b.import_texture(t)?,
                b.import_texture(p)?,
                b.import_texture(s)?,
            ),
            _ => (frame.hits, frame.hits, frame.hits),
        };
        let out = &self.states[1 - self.current];
        let args = [
            b.buffer(bytemuck::bytes_of(&cfg).to_vec())?,
            Res(ticks),
            frame.resources[2],
            frame.hits,
            prev,
            reservoir,
            moments,
            b.overwrite_texture(out)?,
        ];
        b.record(&self.kernel, &args)?;
        Ok(out)
    }
    pub fn publish(&mut self, scene: &QueryView, f: CameraFrame<'_>) {
        self.current = 1 - self.current;
        self.last = Some((Rc::downgrade(&scene.identity), f.number, f.generation));
    }
}
