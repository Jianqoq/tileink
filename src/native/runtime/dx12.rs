mod buffer_cache;
mod context;
mod creation;
mod debug;
mod features;
pub(super) mod graphics;
pub(super) mod ray;
mod retirement;
mod staging;
pub(super) mod statistics;
mod storage;
mod texture_cache;
pub(super) mod timing;
mod validation;
use super::submissions::{Pending, Ticket};
pub(super) use debug::enable_validation;
pub use validation::{Validation, assert_valid};
// Native D3D12 execution for renderer and conformance workloads.
use super::{Result, program::Dispatch};
use retirement::Retirement;
use std::collections::BTreeMap;
use windows::{
    Win32::{
        Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0},
        Graphics::{Direct3D::*, Direct3D12::*, Dxgi::*},
        System::Threading::{CreateEventW, WaitForSingleObject},
    },
    core::Interface,
};

// Keep every GPU owner together. Error-path retention clones this complete
// aggregate, so adding a fence/resource cannot silently omit it from quarantine.
#[derive(Clone)]
struct GpuOwners {
    sdk: u32,
    ray_tier: i32,
    compute_queue: std::cell::OnceCell<Option<AsyncCompute>>,
    compute_commands: Vec<command_cache::Commands>,
    memory_adapter: Option<IDXGIAdapter3>,
    frequency: u64,
    timers: timing::Pool,
    readbacks: buffer_cache::Readbacks,
    textures: texture_cache::Pool,
    device: ID3D12Device,
    messages: Validation,
    queue: ID3D12CommandQueue,
    fence: ID3D12Fence,
    pending: Pending<compute::Frame>,
    staging: buffer_cache::Pool,
    streams: staging::Streams,
    storage: buffer_cache::Pool,
    tables: Vec<compute_tables::Tables>,
    commands: Vec<command_cache::Commands>,
    compute_pipelines: BTreeMap<String, compute_pipeline::Pipeline>,
    cache_identity: Vec<u8>,
}

/// Keep the public timeline on DIRECT. Only the short, private signal
/// from a sky update lives on COMPUTE, and it is joined before retirement.
#[derive(Clone)]
struct AsyncCompute {
    queue: ID3D12CommandQueue,
    done: ID3D12Fence,
}
impl AsyncCompute {
    fn create(device: &ID3D12Device, frequency: u64) -> Option<Self> {
        // SAFETY: Both objects belong to this device and are retained along
        // with pending frames, including on failed submission.
        unsafe {
            let queue: ID3D12CommandQueue = device
                .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                    Type: D3D12_COMMAND_LIST_TYPE_COMPUTE,
                    ..Default::default()
                })
                .ok()?;
            if frequency != 0 && queue.GetTimestampFrequency().ok()? != frequency {
                return None;
            }
            let done = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).ok()?;
            Some(Self { queue, done })
        }
    }
}
pub struct Dx12 {
    pub(super) warmup: super::warmup::Warmup<compute_pipeline::Pipeline>,
    gpu: GpuOwners,
    event: HANDLE,
    retirement: Retirement,
    #[cfg(test)]
    inject_signal_failure: bool,
}

impl Dx12 {
    pub(super) fn supports_compute_shuffle(&self) -> bool {
        let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS1::default();
        // SAFETY: the feature tag and record are both OPTIONS1.
        unsafe {
            features::check(&self.gpu.device, D3D12_FEATURE_D3D12_OPTIONS1, &mut options)
                && options.WaveOps.as_bool()
                && options.WaveLaneCountMin <= 32
                && options.WaveLaneCountMax >= 32
        }
    }

    pub(super) fn reconstruction_device(&self) -> super::reconstruction::Device {
        use windows::core::Interface;
        super::reconstruction::Device {
            logical: self.gpu.device.as_raw() as usize,
            queue: self.gpu.queue.as_raw() as usize,
            ..Default::default()
        }
    }
    pub fn allocate_buffer(&self, size: usize) -> Result<super::buffer::Allocation> {
        Ok(super::buffer::Allocation::Dx12(buffer::create(
            &self.gpu.device,
            size,
            D3D12_HEAP_TYPE_DEFAULT,
            D3D12_RESOURCE_STATE_COMMON,
            D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
            None,
        )?))
    }
    pub fn supports_blocks(&self, format: crate::scene3d::pbr::BlockFormat) -> bool {
        let Some(format) = compute_texture::block_format(format) else {
            return false;
        };
        let mut info = D3D12_FEATURE_DATA_FORMAT_SUPPORT {
            Format: format,
            ..Default::default()
        };
        // SAFETY: feature tag, pointer, lifetime and structure size agree.
        let supported =
            unsafe { features::check(&self.gpu.device, D3D12_FEATURE_FORMAT_SUPPORT, &mut info) };
        supported
            && info
                .Support1
                .contains(D3D12_FORMAT_SUPPORT1_TEXTURE2D | D3D12_FORMAT_SUPPORT1_SHADER_LOAD)
    }
    pub fn allocate_texture(
        &self,
        size: [u32; 2],
        layers: u32,
        _array: bool,
        format: crate::ShaderTextureFormat,
        blocks: Option<crate::scene3d::pbr::BlockFormat>,
    ) -> Result<super::texture::Allocation> {
        let resource = compute_texture::allocate(
            &self.gpu.device,
            size,
            layers,
            format,
            blocks,
            D3D12_RESOURCE_STATE_COMMON,
        )?;
        Ok(super::texture::Allocation::Dx12(std::rc::Rc::new(
            super::texture::Dx12Allocation {
                resource,
                state: std::cell::Cell::new(D3D12_RESOURCE_STATE_COMMON),
                final_state: D3D12_RESOURCE_STATE_COMMON,
            },
        )))
    }
    pub fn validation_queue(&self) -> Validation {
        self.gpu.messages.clone()
    }

    pub fn submit_batch(&mut self, commands: &[Dispatch]) -> Result<Ticket> {
        self.submit_compute(&super::program::record_batch(commands)?)
    }
    pub fn submit_compute(&mut self, batch: &super::compute::ComputeBatch) -> Result<Ticket> {
        self.retirement.wait_value()?;
        self.warmup.before(batch, &mut self.gpu.compute_pipelines)?;
        batch.trim_pipelines(&mut self.gpu.compute_pipelines, self.warmup.reserved());
        compute_pipeline::prepare(
            &self.gpu.device,
            &self.gpu.cache_identity,
            &self.gpu.messages,
            &mut self.gpu.compute_pipelines,
            batch,
        )?;
        let secondary = batch.overlap.eligible(self.gpu.pending.len())
            && self
                .gpu
                .compute_queue
                .get_or_init(|| AsyncCompute::create(&self.gpu.device, self.gpu.frequency))
                .is_some();
        let frame = compute::Frame::record(&mut self.gpu, batch, secondary)?;
        let ticket = self.submit_work(frame)?;
        batch.overlap.submitted.set(secondary);
        Ok(ticket)
    }
    fn submit_work(&mut self, work: compute::Frame) -> Result<Ticket> {
        // Record before registering; uncertain submissions retain every owner.
        let lists = [Some(work.list.cast()?)];
        let synchronization = work.synchronization.clone();
        let secondary = if work.secondary {
            Some(
                self.gpu
                    .compute_queue
                    .get()
                    .and_then(Option::as_ref)
                    .ok_or("missing compute queue")?,
            )
        } else {
            None
        };
        let ticket = self.gpu.pending.track(work)?;
        // SAFETY: Validated waits, resources and command lists belong to this queue; pending work retains all owners until completion or quarantine.
        unsafe {
            self.retirement = Retirement::Unfenced;
            if let Some(sync) = &synchronization {
                for point in &sync.waits {
                    self.gpu.queue.Wait(&point.fence, point.value)?;
                }
            }
            if let Some(branch) = secondary {
                branch.queue.ExecuteCommandLists(&lists);
                branch.queue.Signal(&branch.done, ticket.serial())?;
                self.gpu.queue.Wait(&branch.done, ticket.serial())?;
            } else {
                self.gpu.queue.ExecuteCommandLists(&lists);
            }
            #[cfg(test)]
            if std::mem::take(&mut self.inject_signal_failure) {
                return Err("injected Signal failure after Execute".into());
            }
            if let Some(sync) = &synchronization {
                for point in &sync.signals {
                    self.gpu.queue.Signal(&point.fence, point.value)?;
                }
            }
            self.gpu.queue.Signal(&self.gpu.fence, ticket.serial())?;
        }
        self.gpu.pending.confirm(&ticket)?;
        self.retirement = Retirement::Signaled(ticket.serial());
        Ok(ticket)
    }

    pub const fn unconfirmed(&self) -> bool {
        matches!(self.retirement, Retirement::Unfenced | Retirement::Failed)
    }

    #[cfg(test)]
    pub fn submit(&mut self, command: &super::program::Probe) -> Result<Ticket> {
        self.submit_batch(&[command.clone().into()])
    }

    #[cfg(test)]
    pub fn readback_batch(&mut self, ticket: &Ticket) -> Result<Vec<Vec<u8>>> {
        self.retire_batch(ticket, true)
    }

    pub fn retire_batch(&mut self, ticket: &Ticket, copy: bool) -> Result<Vec<Vec<u8>>> {
        self.gpu.pending.get(ticket)?; // Validate device identity before touching its fence.
        let latest = self.retirement.wait_value()?;
        let completed = match self.wait_until(ticket.serial()) {
            Ok(value) => value,
            Err(error) => {
                self.retirement = Retirement::Failed;
                return Err(error);
            }
        };
        if latest.is_some_and(|value| completed >= value) {
            self.retirement = Retirement::Idle;
        }
        let mut work = self.gpu.pending.take_completed(ticket, completed)?;
        for ray in &work.rays {
            ray.retire()?;
        }
        let result = if copy {
            work.readback()
        } else {
            Ok(Vec::new())
        };
        // Never recycle on Drop or uncertain submission: only a confirmed fence
        // permits overwriting upload memory that belonged to an earlier frame.
        if let Some(stream) = work.stream.take() {
            self.gpu.streams.retire(stream);
        }
        self.gpu.staging.retire(std::mem::take(&mut work.uploads));
        self.gpu.storage.retire(std::mem::take(&mut work.storage));
        if work.secondary {
            self.gpu.compute_commands.push(work.command_owners());
        } else {
            self.gpu.commands.push(work.command_owners());
        }
        for image in work.textures {
            self.gpu.textures.retire(image);
        }
        for output in work.readbacks {
            self.gpu.readbacks.retire(output.resource);
        }
        // Descriptor writes may overwrite a frame only after confirmed completion.
        if let Some(tables) = work.tables.take()
            && !tables.is_empty()
        {
            self.gpu.tables.push(tables);
        }
        result
    }

    #[cfg(test)]
    pub fn readback(&mut self, ticket: &Ticket) -> Result<Vec<u8>> {
        let mut outputs = self.readback_batch(ticket)?;
        if outputs.len() != 1 {
            return Err("expected a single dispatch".into());
        }
        Ok(outputs.remove(0))
    }

    #[cfg(test)]
    pub fn execute(&mut self, case: &super::program::Probe) -> Result<Vec<u8>> {
        let ticket = self.submit(case)?;
        self.readback(&ticket)
    }

    pub fn pending_count(&self) -> usize {
        self.gpu.pending.len()
    }

    pub fn is_complete(&mut self, ticket: &Ticket) -> Result<bool> {
        self.gpu.pending.get(ticket)?;
        self.retirement.wait_value()?;
        // SAFETY: The context retains this fence throughout the completion query.
        let observed = unsafe { self.gpu.fence.GetCompletedValue() };
        if observed == u64::MAX {
            self.retirement = Retirement::Failed;
            return Err("DX12 device removed while polling completion".into());
        }
        Ok(self.gpu.pending.is_completed(ticket, observed)?)
    }

    fn wait_until(&self, value: u64) -> Result<u64> {
        // SAFETY: The context owns the live fence and event; retirement retains queued resources until the requested fence value completes.
        unsafe {
            if self.gpu.fence.GetCompletedValue() == u64::MAX {
                return Err("DX12 device removed".into());
            }
            if self.gpu.fence.GetCompletedValue() < value {
                self.gpu.fence.SetEventOnCompletion(value, self.event)?;
                if WaitForSingleObject(self.event, 30_000) != WAIT_OBJECT_0 {
                    return Err("DX12 fence wait failed".into());
                }
            }
            self.gpu.device.GetDeviceRemovedReason()?;
            let completed = self.gpu.fence.GetCompletedValue();
            if completed == u64::MAX || completed < value {
                return Err("DX12 invalid completion".into());
            }
            Ok(completed)
        }
    }

    fn wait(&mut self) -> Result<()> {
        if let Some(value) = self.retirement.wait_value()? {
            self.retirement = Retirement::Failed;
            self.wait_until(value)?;
            self.retirement = Retirement::Idle;
        }
        Ok(())
    }
}

impl Drop for Dx12 {
    fn drop(&mut self) {
        drop(std::mem::take(&mut self.warmup));
        if let Err(error) = self.wait() {
            eprintln!("native DX12 cleanup could not confirm completion: {error}");
            // Reporting is optional; preserving unknown in-flight owners is not.
            // This fixes teardown panics when ordinary contexts have no info queue.
            if let Some(queue) = &self.gpu.messages.queue {
                // SAFETY: The retained info queue remains live while recording this failure diagnostic.
                unsafe {
                    let _ = queue.AddMessage(
                    D3D12_MESSAGE_CATEGORY_EXECUTION,
                    D3D12_MESSAGE_SEVERITY_ERROR,
                    D3D12_MESSAGE_ID_UNKNOWN,
                    windows::core::s!(
                        "native DX12 cleanup could not confirm completion; resources quarantined"
                    ),
                );
                }
            }
            // Unknown in-flight work cannot be freed safely or waited on a fabricated fence. Quarantine
            // all owners until process teardown, preserving the original error.
            std::mem::forget(self.gpu.clone());
            return;
        }
        // SAFETY: The context owns this event handle exclusively and closes it once after retirement.
        unsafe {
            let _ = CloseHandle(self.event);
        }
    }
}

#[cfg(test)]
mod tests;

#[path = "dx12/buffer.rs"]
mod buffer;
#[path = "dx12/compute.rs"]
mod compute;
mod compute_bindings;
#[path = "dx12/compute_pipeline.rs"]
mod compute_pipeline;
mod compute_resources;

#[path = "dx12/compute_texture.rs"]
mod compute_texture;

#[path = "dx12/compute_tables.rs"]
mod compute_tables;

mod compute_copy;

#[cfg(test)]
impl Dx12 {
    pub(crate) fn import_descriptor(&self) -> crate::native::interop::dx12::ContextDescriptor {
        crate::native::interop::dx12::ContextDescriptor {
            device: self.gpu.device.clone(),
            queue: self.gpu.queue.clone(),
            validation: true,
        }
    }
}

#[path = "dx12/import.rs"]
mod import;

#[path = "dx12/synchronization.rs"]
mod synchronization;

#[cfg(test)]
impl Dx12 {
    pub(crate) fn inject_signal_failure_for_test(&mut self) {
        self.inject_signal_failure = true;
    }
}

#[cfg(test)]
mod command_cache_tests;

mod command_cache;

impl Dx12 {
    pub(super) fn allocation_key(&self) -> u64 {
        self.gpu.device.as_raw() as u64
    }
}
