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
pub(super) use super::dx12::statistics::Counters;
#[cfg(feature = "vulkan")]
pub(super) use super::vulkan::statistics::Counters;
#[cfg(feature = "dx12")]
type List<'a> = &'a windows::Win32::Graphics::Direct3D12::ID3D12GraphicsCommandList;
#[cfg(feature = "vulkan")]
type List<'a> = ash::vk::CommandBuffer;

#[derive(Debug, Clone, serde::Serialize)]
pub struct GpuResourceUse {
    /// Submission-local ID. A geometry table and its AS can share an ID with different kinds.
    pub index: usize,
    pub kind: &'static str,
    pub bytes: u64,
    pub read: bool,
    pub write: bool,
}

#[derive(Debug, serde::Serialize)]
pub struct GpuPassProfile {
    pub name: String,
    /// Logical group declared by the recorder, when one spans this command.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group: Option<&'static str>,
    pub layout: Option<String>,
    pub grid: Option<[u32; 3]>,
    pub indirect: bool,
    /// Hardware count including padded workgroup lanes. None when unavailable.
    pub compute_invocations: Option<u64>,
    pub workgroup: Option<[u32; 3]>,
    /// Nested GPU intervals. BLAS includes the batch's scratch ordering.
    pub blas: Option<Duration>,
    pub tlas: Option<Duration>,
    pub ptlas: Option<Duration>,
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
    group_name: Option<&'static str>,
    work: Timer,
    sync: Option<Timer>,
    count: Cell<usize>,
    active: Cell<bool>,
    mesh_copies: Cell<u64>,
    counter: Option<(std::rc::Rc<Counters>, u32)>,
    group: Option<[u32; 3]>,
    pub(super) build: Option<Box<BuildTimers>>,
}

pub(super) struct BuildTimers {
    pub(super) bottom: Timer,
    pub(super) top: Timer,
    partitioned: bool,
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
            group_name: None,
            work: adapter.timer()?,
            sync,
            count: Cell::default(),
            active: Cell::default(),
            mesh_copies: Cell::default(),
            counter: None,
            group: None,
            build: None,
        })
    }
    pub(super) fn begin(&self, list: List<'_>) -> Result<()> {
        self.active.set(true);
        if let Some((bank, index)) = &self.counter {
            bank.begin(list, *index);
        }
        self.work.mark_start(list)
    }
    pub(super) fn end(&self, list: List<'_>) -> Result<()> {
        self.work.mark_end(list)?;
        if let Some((bank, index)) = &self.counter {
            bank.end(list, *index);
        }
        Ok(())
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
    pub(super) fn copied_mesh_bytes(&self, n: u64) {
        self.mesh_copies.set(self.mesh_copies.get() + n);
    }
    fn sample(&self) -> Result<GpuPassProfile> {
        let synchronization = match &self.sync {
            Some(t) if self.count.get() > 0 => t.elapsed()?,
            _ => Duration::ZERO,
        };
        Ok(GpuPassProfile {
            compute_invocations: self
                .counter
                .as_ref()
                .map(|(bank, i)| bank.read(*i))
                .transpose()?,
            workgroup: self.group,
            blas: self
                .build
                .as_ref()
                .map(|b| b.bottom.elapsed())
                .transpose()?,
            tlas: self
                .build
                .as_ref()
                .filter(|b| !b.partitioned)
                .map(|b| b.top.elapsed())
                .transpose()?,
            ptlas: self
                .build
                .as_ref()
                .filter(|b| b.partitioned)
                .map(|b| b.top.elapsed())
                .transpose()?,
            name: self.layout.name.clone(),
            group: self.group_name,
            layout: self.layout.layout.clone(),
            grid: self.layout.grid,
            indirect: self.layout.indirect,
            elapsed: self.work.elapsed()?,
            synchronization,
            barriers: self.count.get(),
            resources: self.layout.resources.clone(),
            logical_bytes: self.layout.bytes + self.mesh_copies.get(),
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
        let bank = adapter
            .counters(u32::try_from(batch.passes().len())?)?
            .map(std::rc::Rc::new);
        let mut groups = batch.profile_groups.iter().peekable();
        let mut group_name = None;
        let commands = batch
            .commands()
            .iter()
            .enumerate()
            .map(|(step, cmd)| {
                while let Some(&(_, name)) = groups.next_if(|&&(start, _)| start <= step) {
                    group_name = Some(name);
                }
                let mut node = Node::new(adapter, Footprint::command(batch, cmd))?;
                node.group_name = group_name;
                if let Command::Dispatch(index) = cmd {
                    node.group = Some(batch.passes()[*index].artifact().workgroup);
                    if let Some(pool) = &bank {
                        node.counter = Some((std::rc::Rc::clone(pool), u32::try_from(*index)?));
                    }
                }
                if let Command::BuildScene(id, ..) = cmd
                    && let super::compute::Resource::Acceleration(map) =
                        &batch.resources()[id.index()]
                {
                    node.build = Some(Box::new(BuildTimers {
                        bottom: adapter.timer()?,
                        top: adapter.timer()?,
                        partitioned: map.partition.is_some(),
                    }));
                }
                Ok(node)
            })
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
            if let Some(b) = &n.build {
                b.bottom.resolve_profile(list);
                b.top.resolve_profile(list);
            }
            if let Some((bank, i)) = &n.counter {
                bank.resolve(list, *i);
            }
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
