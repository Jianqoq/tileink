//! Available buffers from a fence-confirmed frame, kept separate by heap type.
use std::{rc::Rc, thread};
use windows::Win32::Graphics::Direct3D12::*;

/// Keep small power-of-two buckets. Bulk transfers otherwise nearly double
/// at a boundary and retain that excess across simultaneous frame owners.
pub(super) fn capacity(size: usize) -> Option<usize> {
    let bucket = size.checked_next_power_of_two()?;
    let step = if size >= 8 << 20 { bucket / 16 } else { bucket };
    size.max(1).checked_next_multiple_of(step)
}

#[derive(Clone)]
pub(super) struct Buffer {
    pub resource: ID3D12Resource,
    capacity: u64,
    useful: bool,
}

impl From<ID3D12Resource> for Buffer {
    fn from(resource: ID3D12Resource) -> Self {
        Self {
            // SAFETY: The retained COM resource is live; querying its immutable descriptor does not access mapped memory.
            capacity: unsafe { resource.GetDesc().Width },
            resource,
            useful: true,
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
    acquisitions: u8,
    releasing: Option<Rc<Release>>,
}

// Releasing a bulk upload can unmap hundreds of MiB on the recording
// thread. Only fence-retired cache entries reach here. Keep at most one
// batch outstanding per pool and join it when the last owner goes away.
struct Release(Option<thread::JoinHandle<()>>);

impl Release {
    fn retire<T: Send + 'static>(slot: &mut Option<Rc<Self>>, buffers: Vec<T>) {
        if buffers.is_empty()
            || slot
                .as_ref()
                .is_some_and(|old| old.0.as_ref().is_some_and(|task| !task.is_finished()))
        {
            // Backpressure: drop inline if the previous release is still busy.
            return;
        }
        // On spawn failure the closure drops its resources synchronously.
        *slot = thread::Builder::new()
            .name("tileink-upload-release".into())
            .spawn(move || drop(buffers))
            .ok()
            .map(|task| Rc::new(Self(Some(task))));
    }
}

impl Drop for Release {
    fn drop(&mut self) {
        if let Some(task) = self.0.take() {
            let _ = task.join();
        }
    }
}

impl Pool {
    pub fn acquire_uploads(&mut self, count: usize) -> Available {
        self.acquire_inner(count, true)
    }

    pub fn acquire(&mut self, count: usize) -> Available {
        self.acquire_inner(count, false)
    }

    fn acquire_inner(&mut self, count: usize, uploads: bool) -> Available {
        // A small dispatch can keep taking a bulk setup buffer forever.
        // Include retired sets skipped by best fit, never in-flight resources.
        // Two windows protect recurring large submissions during resize.
        self.acquisitions += 1;
        if self.acquisitions == 8 {
            self.acquisitions = 0;
            let expired = |b: &mut Buffer| b.capacity >= 8 << 20 && !std::mem::take(&mut b.useful);
            let mut retired = Vec::new();
            for set in self
                .frames
                .iter_mut()
                .chain(std::iter::once(&mut self.idle))
            {
                let stale = set.extract_if(.., expired);
                if uploads {
                    retired.extend(stale);
                } else {
                    stale.for_each(drop);
                }
            }
            self.frames.retain(|set| !set.is_empty());
            Release::retire(&mut self.releasing, retired);
        }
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
        (index < self.0.len()).then(|| {
            let mut buffer = self.0.remove(index);
            buffer.useful |= size as u64 > buffer.capacity / 4;
            buffer
        })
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

#[cfg(test)]
mod memory_cache_tests {
    use super::super::{Dx12, Result, storage};
    use super::{Pool, Release};
    #[test]
    fn expired_bulk_upload_release_is_off_thread_and_bounded() {
        use std::sync::mpsc;
        use std::thread;
        use std::time::Duration;
        struct Label(mpsc::Sender<thread::ThreadId>, Option<mpsc::Receiver<()>>);
        impl Drop for Label {
            fn drop(&mut self) {
                let _ = self.0.send(thread::current().id());
                if let Some(gate) = &self.1 {
                    let _ = gate.recv_timeout(Duration::from_secs(5));
                }
            }
        }
        let (send, ids) = mpsc::channel();
        let (resume, wait) = mpsc::channel();
        let mut slot = None;
        Release::retire(&mut slot, vec![Label(send.clone(), Some(wait))]);
        assert_ne!(ids.recv().unwrap(), thread::current().id());
        Release::retire(&mut slot, vec![Label(send, None)]);
        assert_eq!(ids.recv().unwrap(), thread::current().id());
        resume.send(()).unwrap();
        drop(slot);
    }

    #[test]
    fn transfer_buckets_cover_requests_without_doubling_bulk_packets() {
        for (size, bytes) in [
            (1, 1),
            (257, 512),
            (1 << 23, 1 << 23),
            ((1 << 24) + 1, 18 << 20),
            (48_021_504, 48 << 20),
        ] {
            assert_eq!(super::capacity(size), Some(bytes));
        }
        assert_eq!(super::capacity(usize::MAX), None);
    }

    #[test]
    #[ignore = "requires explicitly pinned physical GPU; run with --ignored"]
    fn oversized_and_stranded_buffers_expire_but_recurring_sizes_survive() -> Result<()> {
        const BULK: usize = 16 << 20;
        let context = Dx12::new(&std::env::var("TILEINK_NATIVE_GPU")?)?;
        let mut pool = Pool::default();
        let submit = |pool: &mut Pool, sizes: &[usize]| -> Result<()> {
            let mut free = pool.acquire(sizes.len());
            let buffers = sizes
                .iter()
                .map(|&size| storage::prepare(&context.gpu.device, size, &mut free))
                .collect::<Result<Vec<_>>>()?;
            pool.release_unused(free);
            pool.retire(buffers);
            Ok(())
        };
        // A smaller batch reuses one reservation, leaving the other idle.
        submit(&mut pool, &[BULK, BULK])?;
        for i in 0..96 {
            submit(&mut pool, &[if i % 8 == 0 { BULK } else { 256 }])?;
            assert!(
                pool.frames
                    .last()
                    .is_some_and(|v| v[0].capacity >= BULK as u64)
            );
        }
        assert!(pool.idle.iter().all(|b| b.capacity < BULK as u64));
        for _ in 0..96 {
            submit(&mut pool, &[256])?;
        }
        assert!(
            pool.frames
                .iter()
                .flatten()
                .all(|b| b.capacity < BULK as u64)
        );
        Ok(())
    }
}
