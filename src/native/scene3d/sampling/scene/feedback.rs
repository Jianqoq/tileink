//! GPU cost feedback uses the previous submission. Sampling never allocates
//! based on the outcome of a draw from the frame being estimated.
use super::super::resident::{build, params, texture};
use super::{CameraFrame, GpuVisibility, QueryView, Result, invalid, visibility::Recorded};
use crate::native::runtime::buffer::Buffer;
use crate::{NativeError, NativeShaderResource as Res, NativeTexture, ShaderPipeline};
use std::rc::{Rc, Weak};

/// Spatial resolution of timing feedback. Each pixel still draws independent keys.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FeedbackRate {
    #[default]
    Pixel,
    /// One rotating representative per 2×2 quad. Saves 75% of the history
    /// storage at even sizes. Rapid changes within a quad may be missed.
    Quad,
}
pub(super) struct Budget {
    size: [u32; 2],
    rate: FeedbackRate,
    min: u32,
    target: f32,
    ticks: Buffer,
    tick: (f32, u32),
    standalone: Option<ShaderPipeline>,
    states: [NativeTexture; 2],
    current: usize,
    last: Option<(Weak<()>, u32, u32)>,
}
impl Budget {
    pub fn new(
        pass: &GpuVisibility,
        min: u32,
        target: f32,
        rate: FeedbackRate,
        rotates: bool,
    ) -> Result<Self> {
        if !(1..=65536).contains(&min) || !target.is_normal() || target <= 0. {
            return Err(invalid("invalid adaptive limits"));
        }
        let (d, size) = pass.extent();
        let adapter = &d.context.adapter;
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        let tick = adapter.timer().map_err(NativeError::Recording)?.tick_info();
        #[cfg(feature = "metal")]
        let tick = (0., 0);
        let grid = if rate == FeedbackRate::Quad {
            size.map(|v| v.div_ceil(2))
        } else {
            size
        };
        let standalone = (rate == FeedbackRate::Quad || !rotates)
            .then(|| {
                build(
                    grid,
                    &[
                        "raw_data",
                        "objects",
                        "receivers",
                        "past",
                        "sampled",
                        "moments",
                    ],
                    concat!(
                        "\n// TI_SCENE_FUNCTIONS\n",
                        include_str!("../../../../shaders/sampling/scene/feedback.hlsli")
                    ),
                    "",
                    "if(all(p<((settings.region.xy+settings.layout_info.z)>>settings.layout_info.z)))dst[p]=ti_feedback(settings,p);}",
                )
            })
            .transpose()?;
        Ok(Self {
            min,
            target,
            ticks: Buffer::new(adapter, 16).map_err(NativeError::Recording)?,
            tick,
            standalone,
            size,
            rate,
            states: [texture(d, grid)?, texture(d, grid)?],
            current: 0,
            last: None,
        })
    }
    pub fn matches(&self, limits: (u32, f32), rate: FeedbackRate) -> bool {
        (self.min, self.target) == limits && self.rate == rate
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
    ) -> Result<Option<&NativeTexture>> {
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
        let prior = self
            .last
            .as_ref()
            .filter(|(_, n, g)| *g == f.generation && n.wrapping_add(1) == f.number);
        // The edit mask belongs to an edge between snapshots. Reusing a
        // snapshot does not repeat the change that produced it.
        let unchanged = prior.is_some_and(|(id, _, _)| id.ptr_eq(&Rc::downgrade(&scene.identity)));
        let adjacent =
            prior.is_some_and(|(id, _, _)| scene.parent.as_ref().is_some_and(|p| p.ptr_eq(id)));
        let mut cfg = params(self.size);
        cfg[0][2] = self.min;
        cfg[0][3] = f.draws;
        cfg[1] = [
            self.target.to_bits(),
            self.tick.0.to_bits(),
            self.tick.1,
            u32::from(unchanged || adjacent),
        ];
        cfg[3] = [0.05f32.to_bits(), 0.85f32.to_bits(), 0, 0];
        cfg[4] = [
            1,
            u32::from(adjacent && scene.resident_motion()),
            u32::from(self.rate == FeedbackRate::Quad),
            f.number,
        ];
        let (prev, reservoir, moments) = match (old, pool, self.output()) {
            (Some(t), Some(p), Some(s)) => (
                b.import_texture(t)?,
                b.import_texture(p)?,
                b.import_texture(s)?,
            ),
            _ => (frame.hits, frame.hits, frame.hits),
        };
        let out = &self.states[1 - self.current];
        let config = b.buffer(bytemuck::bytes_of(&cfg).to_vec())?;
        let dst = b.overwrite_texture(out)?;
        if let Some(kernel) = &self.standalone {
            // Finish shared quad observations before their consumers run.
            // A single reservoir also needs this barrier: reprojection may
            // read a neighbor that another generation lane would overwrite.
            b.record(
                kernel,
                &[
                    config,
                    Res(ticks),
                    frame.resources[2],
                    frame.hits,
                    prev,
                    reservoir,
                    moments,
                    dst,
                ],
            )?;
            Ok(Some(out))
        } else {
            // A pixel has exactly one writer. Keep its draw count in a
            // register while publishing moments for the following frame.
            frame.feedback = Some([config, Res(ticks), prev, reservoir, moments, dst]);
            Ok(None)
        }
    }
    pub fn publish(&mut self, scene: &QueryView, f: CameraFrame<'_>) {
        self.current = 1 - self.current;
        self.last = Some((Rc::downgrade(&scene.identity), f.number, f.generation));
    }
}
