//! Per-command diagnostics are independent from the hot submission timer.
//! Read only after retirement. Both the frame and the receipt hold a lease.
use super::{
    Result, Timer,
    adapter::Adapter,
    compute::{Command, ComputeBatch},
};
use std::{cell::Cell, time::Duration};
mod footprint;
use footprint::Footprint;

#[cfg(feature = "dx12")]
type List<'a> = &'a windows::Win32::Graphics::Direct3D12::ID3D12GraphicsCommandList;
#[cfg(feature = "vulkan")]
type List<'a> = ash::vk::CommandBuffer;

#[derive(Debug, Clone, serde::Serialize)]
pub struct GpuResourceUse {
    /// Submission-local ID, also used for indirect arguments and table members.
    pub index: usize,
    pub kind: &'static str,
    pub bytes: u64,
    pub read: bool,
    pub write: bool,
}

#[derive(Debug, serde::Serialize)]
pub struct GpuPassProfile {
    pub name: String,
    pub layout: Option<String>,
    pub grid: Option<[u32; 3]>,
    pub indirect: bool,
    pub elapsed: Duration,
    /// Timestamp interval around explicit dispatch barriers, including
    /// instrumentation overhead. This is not a hardware stall counter.
    pub synchronization: Duration,
    pub barriers: usize,
    pub resources: Vec<GpuResourceUse>,
    /// Sum of unique read/write binding extents, or logical transfer bytes.
    /// Excludes cache effects, invocation counts and hidden driver traffic.
    pub logical_bytes: u64,
}
impl GpuPassProfile {
    /// Logical bytes per nanosecond (decimal GB/s). A proxy for workload,
    /// not physical DRAM bandwidth. Empty intervals have no rate.
    #[must_use]
    pub fn logical_gb_per_second(&self) -> Option<f64> {
        (!self.elapsed.is_zero())
            .then(|| self.logical_bytes as f64 / self.elapsed.as_nanos() as f64)
    }
}

#[derive(Debug, serde::Serialize)]
pub struct GpuSubmissionProfile {
    pub elapsed: Duration,
    /// Host time spent completing the receipt, including readback and retirement.
    pub completion_wait: Duration,
    pub passes: Vec<GpuPassProfile>,
}

pub(crate) struct Node {
    layout: Footprint,
    work: Timer,
    sync: Option<Timer>,
    count: Cell<usize>,
    active: Cell<bool>,
}

impl Node {
    fn new(adapter: &Adapter, layout: Footprint) -> Result<Self> {
        let sync = layout
            .layout
            .as_ref()
            .map(|_| adapter.timer())
            .transpose()?;
        Ok(Self {
            layout,
            work: adapter.timer()?,
            sync,
            count: Cell::default(),
            active: Cell::default(),
        })
    }
    pub(super) fn begin(&self, list: List<'_>) -> Result<()> {
        self.active.set(true);
        self.work.mark_start(list)
    }
    pub(super) fn end(&self, list: List<'_>) -> Result<()> {
        self.work.mark_end(list)
    }
    pub(super) fn before_barriers(&self, list: List<'_>, count: usize) -> Result<()> {
        if count > 0
            && let Some(timer) = &self.sync
        {
            self.count.set(count);
            timer.mark_start(list)?;
        }
        Ok(())
    }
    pub(super) fn after_barriers(&self, list: List<'_>) -> Result<()> {
        if self.count.get() > 0
            && let Some(timer) = &self.sync
        {
            timer.mark_end(list)?;
        }
        Ok(())
    }
    fn sample(&self) -> Result<GpuPassProfile> {
        let synchronization = match &self.sync {
            Some(t) if self.count.get() > 0 => t.elapsed()?,
            _ => Duration::ZERO,
        };
        Ok(GpuPassProfile {
            name: self.layout.name.clone(),
            layout: self.layout.layout.clone(),
            grid: self.layout.grid,
            indirect: self.layout.indirect,
            elapsed: self.work.elapsed()?,
            synchronization,
            barriers: self.count.get(),
            resources: self.layout.resources.clone(),
            logical_bytes: self.layout.bytes,
        })
    }
}

pub(crate) struct Capture {
    pub(super) setup: Node,
    pub(super) commands: Vec<Node>,
    pub(super) graphics: Option<Node>,
    pub(super) finish: Node,
}
impl Capture {
    pub(crate) fn new(adapter: &Adapter, batch: &ComputeBatch) -> Result<Self> {
        let commands = batch
            .commands()
            .iter()
            .map(|cmd| Node::new(adapter, Footprint::command(batch, cmd)))
            .collect::<Result<_>>()?;
        Ok(Self {
            setup: Node::new(adapter, Footprint::transfers(batch, true))?,
            commands,
            graphics: batch
                .graphics
                .as_ref()
                .map(|pass| Node::new(adapter, Footprint::graphics(batch, pass)))
                .transpose()?,
            finish: Node::new(adapter, Footprint::transfers(batch, false))?,
        })
    }
    fn active(&self) -> impl Iterator<Item = &Node> {
        std::iter::once(&self.setup)
            .chain(&self.commands)
            .chain(&self.graphics)
            .chain(std::iter::once(&self.finish))
            .filter(|s| s.active.get())
    }
    #[cfg(feature = "dx12")]
    pub(super) fn resolve(&self, list: List<'_>) {
        for n in self.active() {
            n.work.resolve_profile(list);
            if let Some(t) = &n.sync
                && n.count.get() > 0
            {
                t.resolve_profile(list);
            }
        }
    }
    pub(crate) fn samples(&self) -> Result<Vec<GpuPassProfile>> {
        self.active().map(Node::sample).collect()
    }
}

impl crate::NativeSubmission {
    /// Wait on this submission's fence and read its own markers. Returns
    /// None for an unprofiled or already-completed empty submission.
    /// # Errors
    /// Propagates submission completion and timestamp readback errors.
    pub fn wait_with_gpu_profile(
        self,
    ) -> std::result::Result<Option<GpuSubmissionProfile>, crate::NativeError> {
        let start = std::time::Instant::now();
        self.readback()?;
        let completion_wait = start.elapsed();
        let Some(receipt) = self.receipt.as_ref() else {
            return Ok(None);
        };
        let (Some(profile), Some(timer)) = (&receipt.profile, &receipt.timer) else {
            return Ok(None);
        };
        Ok(Some(GpuSubmissionProfile {
            elapsed: timer.elapsed().map_err(crate::NativeError::Readback)?,
            passes: profile.samples().map_err(crate::NativeError::Readback)?,
            completion_wait,
        }))
    }
}
