//! Available buffers from a fence-confirmed frame, kept separate by heap type.
use windows::Win32::Graphics::Direct3D12::*;

#[derive(Clone)]
pub(super) struct Buffer {
    pub resource: ID3D12Resource,
    capacity: u64,
}

impl From<ID3D12Resource> for Buffer {
    fn from(resource: ID3D12Resource) -> Self {
        Self {
            // SAFETY: The retained COM resource is live; querying its immutable descriptor does not access mapped memory.
            capacity: unsafe { resource.GetDesc().Width },
            resource,
        }
    }
}

/// A free list per completed submission. Keeping only the last retired frame
/// loses the other frame slots whenever resize drains the whole pipeline.
/// A list is created only when none is free, bounding the count by peak overlap.
#[derive(Clone, Default)]
pub(super) struct Pool {
    pub(super) frames: Vec<Vec<Buffer>>,
    idle: Vec<Buffer>,
    peak_frame_capacity: u64,
}

impl Pool {
    pub fn acquire(&mut self, count: usize) -> Available {
        // A geometry submission can use thousands of short-lived buffers,
        // followed by post effects using just one. LIFO swaps their sets
        // every frame and overflows the spare pool. Match retired sets by
        // cardinality first, keeping LIFO order when equally suitable.
        let Some(index) = self
            .frames
            .iter()
            .enumerate()
            .rev()
            .min_by_key(|(_, set)| set.len().abs_diff(count))
            .map(|(i, _)| i)
        else {
            return std::mem::take(&mut self.idle).into();
        };
        let mut resources = self.frames.swap_remove(index);
        resources.append(&mut self.idle);
        resources.into()
    }

    #[allow(
        clippy::expect_used,
        reason = "An over-budget pool is nonempty, so its smallest idle buffer exists"
    )]
    pub fn release_unused(&mut self, available: Available) {
        // Completed buffers skipped by a smaller frame remain available for a
        // later size instead of being destroyed and reallocated on every resize.
        self.idle.extend(available.0);
        let budget = self.peak_frame_capacity.saturating_mul(3);
        let mut total: u64 = self.idle.iter().map(|buffer| buffer.capacity).sum();
        while self.idle.len() > 256 || total > budget {
            let (index, capacity) = self
                .idle
                .iter()
                .enumerate()
                .min_by_key(|(_, buffer)| buffer.capacity)
                .map(|(index, buffer)| (index, buffer.capacity))
                .expect("idle pool exceeds budget");
            total -= capacity;
            self.idle.swap_remove(index);
        }
    }

    pub fn retire(&mut self, resources: Vec<Buffer>) {
        if !resources.is_empty() {
            self.peak_frame_capacity = self
                .peak_frame_capacity
                .max(resources.iter().map(|buffer| buffer.capacity).sum());
            self.frames.push(resources);
        }
    }
}

pub(super) struct Available(Vec<Buffer>);

impl From<Vec<Buffer>> for Available {
    fn from(mut resources: Vec<Buffer>) -> Self {
        // Capacity is immutable and travels with the COM owner. Reindex in place
        // instead of allocating and querying resource descriptions every frame.
        resources.sort_unstable_by_key(|buffer| buffer.capacity);
        Self(resources)
    }
}

impl Available {
    pub fn take(&mut self, size: usize) -> Option<Buffer> {
        // Recording order changes with scene contents. Best fit preserves larger
        // buffers for later requests instead of reallocating them every frame.
        let index = self
            .0
            .partition_point(|buffer| buffer.capacity < size as u64);
        (index < self.0.len()).then(|| self.0.remove(index))
    }
}

/// Readbacks stay in `COPY_DEST`. Only the fence-confirmed and unmapped
/// allocation is cached. Each output retains its own length and footprints.
#[derive(Clone, Default)]
pub(super) struct Readbacks {
    idle: Vec<Buffer>,
    bytes: u64,
}
impl Readbacks {
    pub(super) fn acquire(
        &mut self,
        device: &ID3D12Device,
        size: usize,
    ) -> super::Result<ID3D12Resource> {
        if let Some((i, _)) = self
            .idle
            .iter()
            .enumerate()
            .filter(|(_, b)| b.capacity >= size as u64)
            .min_by_key(|(_, b)| b.capacity)
        {
            let b = self.idle.swap_remove(i);
            self.bytes -= b.capacity;
            return Ok(b.resource);
        }
        super::buffer::create(
            device,
            size,
            D3D12_HEAP_TYPE_READBACK,
            D3D12_RESOURCE_STATE_COPY_DEST,
            D3D12_RESOURCE_FLAG_NONE,
            None,
        )
    }
    pub(super) fn retire(&mut self, resource: ID3D12Resource) {
        const LIMIT: u64 = 32 * 1024 * 1024;
        let b = Buffer::from(resource);
        if b.capacity > LIMIT {
            return;
        }
        while self.idle.len() >= 64 || self.bytes + b.capacity > LIMIT {
            self.bytes -= self.idle.remove(0).capacity;
        }
        self.bytes += b.capacity;
        self.idle.push(b);
    }
}
