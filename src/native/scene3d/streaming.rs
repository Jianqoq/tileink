//! Explicit, full-resolution geometry residency for fixed-layout ray scenes.
//!
//! Pages are identified by their source handles, independent of asset names,
//! camera location or material. Required geometry is always supplied in full.
//! Optional hints can start loading earlier but never change visibility.
//! For background BLAS preparation enable [`NativeContext::set_gpu_timing`]
//! before creating the renderer and retire the returned frames normally.
//! Without timestamps hints only prepare host data.

mod budget;
mod page;
pub use page::MeshPage;

use super::{
    Geometry, Mesh, NativeContext, NativeError, Renderer3D, SceneFrame, Vertex, View, graphics,
    invalid,
    sampling::{
        SamplingDevice,
        scene::{Light, QueryCache},
    },
};
use crate::NativeTexture;
use page::Decoded;
use rayon::{ThreadPool, ThreadPoolBuilder};
use rustc_hash::FxHashMap;
use std::{
    cell::RefCell,
    cmp::Reverse,
    panic::{AssertUnwindSafe, catch_unwind},
    rc::Rc,
    sync::mpsc::{self, Receiver, TryRecvError},
    time::{Duration, Instant},
};

/// Limits apply to the streaming cache, not unrelated render targets, the
/// rest of the scene or allocations still owned by GPU submissions.
#[derive(Clone, Copy, Debug)]
pub struct StreamBudget {
    /// Target for geometry and its associated acceleration structures.
    pub device_bytes: u64,
    /// Maximum decoded and decoding geometry bytes for background loads.
    pub host_bytes: u64,
    /// Maximum simultaneous reader callbacks. Must be nonzero.
    pub workers: usize,
    /// Optional tighter bound on background work. With `None` the renderer
    /// measures the normal frame-time distribution.
    pub frame_time: Option<Duration>,
}

/// Per-frame decisions and current logical residency.
#[derive(Default, Clone, Copy, Debug)]
pub struct StreamStats {
    /// Logical vertex, index and BLAS bytes retained by the page cache.
    pub resident_bytes: u64,
    /// Reserved decoder storage, reusable scratch and upload buffers.
    pub host_bytes: u64,
    /// Device pages released by this cache during the last frame.
    pub evicted: usize,
    /// Retired transfer buffers reused in place of a new host allocation.
    pub staging_reuses: usize,
    /// Mandatory uploads, including pages already decoded on a worker.
    pub loaded: usize,
    /// Hinted reads started on workers.
    pub prefetched: usize,
    /// Optional uploads and BLAS builds submitted after visible work.
    pub promoted: usize,
    /// Speculative reads or allocations that failed without affecting a draw.
    pub failed_hints: usize,
    /// Wall time resolving the working set, before recording the ray passes.
    pub required_time: Duration,
}

enum State {
    Queued,
    Reading(Receiver<Result<Decoded, String>>),
    Prepared(Box<Decoded>),
    Device(Box<Mesh>),
}

struct Entry {
    page: MeshPage,
    // Resolve simultaneous requests by insertion order, not heap address.
    order: u64,
    state: State,
    touched: u64,
    // First frame by which a caller expects to need this page.
    due: Option<u64>,
}

impl Entry {
    fn workspace(&self) -> u64 {
        // One CPU workspace and one exclusively owned staging buffer.
        match self.state {
            State::Reading(_) | State::Prepared(_) => self.page.bytes() * 2,
            _ => 0,
        }
    }

    fn bytes(&self) -> u64 {
        match &self.state {
            State::Device(mesh) => self.page.bytes() + mesh.lod.as_ref().map_or(0, |l| l.bytes()),
            _ => 0,
        }
    }

    fn start(
        &mut self,
        pool: &ThreadPool,
        allow_faces: bool,
        upload: graphics::Transfer,
        scratch: Option<page::Scratch>,
    ) {
        let page = self.page.clone();
        let (tx, rx) = mpsc::sync_channel(1);
        self.state = State::Reading(rx);
        pool.spawn(move || {
            let result = catch_unwind(AssertUnwindSafe(|| {
                page.decode(upload, allow_faces, scratch)
            }))
            .unwrap_or_else(|_| Err("mesh reader panicked".into()));
            let _ = tx.send(result);
        });
    }

    fn receive(&mut self, required: bool) -> Result<(), NativeError> {
        let State::Reading(rx) = &self.state else {
            return Ok(());
        };
        let result = if required {
            rx.recv().map_err(|_| invalid("mesh reader stopped"))?
        } else {
            match rx.try_recv() {
                Ok(result) => result,
                Err(TryRecvError::Empty) => return Ok(()),
                Err(TryRecvError::Disconnected) => return Err(invalid("mesh reader stopped")),
            }
        };
        self.state = State::Prepared(Box::new(result.map_err(|e| invalid(&e))?));
        Ok(())
    }
}

/// A per-device cache shared by successive scene frames. Keep this object
/// alive across cuts. Its workers only write exclusive, unsubmitted host buffers.
pub struct GeometryStream {
    pool: ThreadPool,
    scratch: Vec<page::Scratch>,
    scratch_bytes: u64,
    decoding_bytes: u64,
    staging: Rc<RefCell<graphics::UploadCache>>,
    pages: FxHashMap<usize, Entry>,
    sequence: u64,
    clock: u64,
    limits: StreamBudget,
    budget: budget::Budget,
    demand: budget::Demand,
    stats: StreamStats,
    allow_faces: bool,
    // The Vulkan buffers in the pool must be destroyed before the adapter.
    device: SamplingDevice,
    context: NativeContext,
}

impl Drop for GeometryStream {
    fn drop(&mut self) {
        // Workers own only fresh host buffers, never the device. Returning
        // them before the last context is released also covers cancellation.
        for (_, p) in self.pages.drain() {
            if let State::Reading(rx) = p.state {
                let _ = rx.recv();
            }
        }
    }
}

impl GeometryStream {
    /// # Errors
    /// Requires a ray-query device, nonzero worker count and a valid
    /// optional frame duration. Reports thread creation failures.
    pub fn new(context: &NativeContext, limits: StreamBudget) -> Result<Self, NativeError> {
        let device = SamplingDevice::new(context);
        if !device.supports_ray_queries()
            || limits.workers == 0
            || limits.frame_time == Some(Duration::ZERO)
        {
            return Err(invalid(
                "invalid geometry streaming limits or missing ray queries",
            ));
        }
        let pool = ThreadPoolBuilder::new()
            .num_threads(limits.workers)
            .thread_name(|i| format!("tileink-mesh-{i}"))
            .build()
            .map_err(|e| NativeError::Initialization(Box::new(e)))?;
        Ok(Self {
            context: context.clone(),
            device,
            pool,
            scratch: Vec::new(),
            scratch_bytes: 0,
            decoding_bytes: 0,
            limits,
            clock: 0,
            sequence: 0,
            pages: FxHashMap::default(),
            budget: budget::Budget::default(),
            stats: StreamStats::default(),
            demand: budget::Demand::default(),
            staging: Rc::new(RefCell::new(graphics::UploadCache::new(
                usize::try_from(limits.host_bytes).unwrap_or(usize::MAX),
            ))),
            allow_faces: context.adapter.opacity_micromaps(),
        })
    }

    fn entry(&mut self, page: &MeshPage) -> &mut Entry {
        self.pages.entry(page.key()).or_insert_with(|| {
            self.sequence = self.sequence.wrapping_add(1);
            Entry {
                page: page.clone(),
                order: self.sequence,
                state: State::Queued,
                touched: 0,
                due: None,
            }
        })
    }

    /// Hint that an immutable page may be needed in the next `frames` frames.
    /// A hint expires automatically. It grants no permission to render a
    /// substitute and is never required for correct output.
    pub fn prefetch(&mut self, page: &MeshPage, frames: u32) {
        let due = self.clock.saturating_add(u64::from(frames).max(1));
        let entry = self.entry(page);
        entry.due = Some(entry.due.map_or(due, |prev| prev.min(due)));
    }

    /// Cancel outstanding hints. Already submitted GPU work retires normally.
    pub fn cancel_prefetch(&mut self) {
        for p in self.pages.values_mut() {
            p.due = None;
        }
    }

    /// Last frame's decisions, including any mandatory over-budget working set.
    #[must_use]
    pub fn stats(&self) -> StreamStats {
        StreamStats {
            resident_bytes: self.resident(),
            host_bytes: self.host(),
            ..self.stats
        }
    }

    fn resident(&self) -> u64 {
        self.pages.values().map(Entry::bytes).sum()
    }
    fn active_host(&self) -> u64 {
        self.decoding_bytes + self.staging.borrow().in_flight() as u64
    }
    fn host(&self) -> u64 {
        self.decoding_bytes + self.staging.borrow().bytes() as u64 + self.scratch_bytes
    }
    fn trim_host(&mut self) {
        let remain = self.limits.host_bytes.saturating_sub(self.active_host());
        while self.scratch_bytes > remain {
            let Some(buffer) = self.scratch.pop() else {
                break;
            };
            self.scratch_bytes -= buffer.bytes();
        }
        self.staging
            .borrow_mut()
            .trim(usize::try_from(remain - self.scratch_bytes).unwrap_or(usize::MAX));
    }
    fn upload(&mut self, mut decoded: Decoded) -> Result<Mesh, NativeError> {
        if let Some(s) = decoded.scratch.take() {
            self.scratch_bytes += s.bytes();
            self.scratch.push(s);
        }
        let mesh = decoded.upload(&self.context, &self.staging);
        self.trim_host();
        mesh
    }

    fn start(&mut self, key: usize) -> Result<(), NativeError> {
        let p = self
            .pages
            .get_mut(&key)
            .ok_or_else(|| invalid("missing page request"))?;
        let (upload, reused) = p.page.reserve(&self.context, &self.staging)?;
        self.stats.staging_reuses += usize::from(reused);
        let cached = self
            .scratch
            .iter()
            .position(|s| s.matches(&p.page))
            .map(|i| self.scratch.swap_remove(i));
        if let Some(s) = &cached {
            self.scratch_bytes -= s.bytes();
        }
        p.start(&self.pool, self.allow_faces, upload, cached);
        self.decoding_bytes += p.workspace();
        self.trim_host();
        Ok(())
    }

    // Reconcile the cache target with real pressure on the adapter. A hint
    // may displace idle pages only if the entire request fits. Visible work
    // always takes priority, even over the earliest outstanding hint.
    fn make_room(&mut self, reserve: u64, optional: bool) -> bool {
        let used = self.resident();
        if used == 0 && !optional {
            return true;
        }
        let memory = self.context.memory_usage();
        if optional && memory.is_none_or(|m| m.budget_bytes.saturating_sub(m.used_bytes) < reserve)
        {
            // Evicted entries can still be pinned by queue submissions.
            // Never spend anticipated driver headroom on optional work.
            return false;
        }
        let pressure = memory.map_or(0, |m| {
            m.used_bytes
                .saturating_add(reserve)
                .saturating_sub(m.budget_bytes)
        });
        let mut deficit = used
            .saturating_add(reserve)
            .saturating_sub(self.limits.device_bytes)
            .max(pressure);
        if deficit == 0 {
            return true;
        }
        let mut idle: Vec<_> = self
            .pages
            .iter()
            .filter(|(_, p)| {
                p.touched != self.clock
                    && matches!(p.state, State::Device(_))
                    && (!optional || p.due.is_none())
            })
            .map(|(&key, p)| {
                (
                    p.due.is_some(),
                    Reverse(p.due),
                    p.touched,
                    p.order,
                    key,
                    p.bytes(),
                )
            })
            .collect();
        if optional && idle.iter().map(|t| t.5).sum::<u64>() < deficit {
            return false;
        }
        idle.sort_unstable();
        for (_, _, _, _, key, bytes) in idle {
            self.pages.remove(&key);
            self.stats.evicted += 1;
            deficit = deficit.saturating_sub(bytes);
            if deficit == 0 {
                return true;
            }
        }
        false
    }

    fn poll(&mut self) {
        self.budget.poll();
        // Account for work as each entry changes state. Rescanning the
        // entire cache per request makes a multi-page cut quadratic.
        self.pages.retain(|_, page| {
            if page.touched == self.clock {
                return true;
            }
            if page.due.is_some_and(|d| d <= self.clock) {
                page.due = None;
            }
            let keep = if page.receive(false).is_err() {
                self.stats.failed_hints += 1;
                false
            } else {
                page.due.is_some() || matches!(page.state, State::Device(_) | State::Reading(_))
            };
            if !keep {
                self.decoding_bytes -= page.workspace();
            }
            keep
        });
    }

    fn take_request(&mut self, key: usize) -> Result<Entry, NativeError> {
        let page = self
            .pages
            .remove(&key)
            .ok_or_else(|| invalid("missing stream request"))?;
        self.decoding_bytes -= page.workspace();
        Ok(page)
    }

    /// Resolve the complete current working set. Use this for an initial
    /// full scene submission. Subsequent [`Renderer3D::render_streamed_rays`]
    /// calls do it automatically. Active pages win over the cache target,
    /// even when a single mesh is larger than the entire target.
    ///
    /// # Errors
    /// Propagates required I/O, validation and device allocation failures.
    pub fn require(&mut self, pages: &[&MeshPage]) -> Result<(), NativeError> {
        let start = Instant::now();
        self.stats = StreamStats::default();
        self.demand = budget::Demand::default();
        self.clock = self.clock.saturating_add(1);
        let now = self.clock;
        let mut missing = Vec::new();
        for page in pages {
            let p = self.entry(page);
            if p.touched == now {
                continue;
            }
            p.touched = now;
            p.due = None;
            if !matches!(p.state, State::Device(_)) {
                missing.push(page.key());
            }
        }
        self.poll();
        let reserve = missing.iter().map(|key| self.pages[key].page.bytes()).sum();
        if reserve > 0 || self.pages.len() > pages.len() {
            self.make_room(reserve, false);
        }
        let mut next = 0;
        for &key in &missing {
            // Bound parallel bursts. At least one required page must make
            // progress even if speculative reads occupy the host cache.
            while let Some(&pending) = missing.get(next) {
                let page = &self.pages[&pending];
                if matches!(page.state, State::Queued) {
                    if pending != key
                        && self.active_host().saturating_add(2 * page.page.bytes())
                            > self.limits.host_bytes
                    {
                        break;
                    }
                    self.start(pending)?;
                }
                next += 1;
            }
            let mut p = self.take_request(key)?;
            p.receive(true)?;
            let State::Prepared(decoded) = p.state else {
                return Err(invalid("missing decoded page"));
            };
            let bind = Instant::now();
            let mesh = self.upload(*decoded)?;
            self.demand.bytes += p.page.bytes();
            self.demand.bind += bind.elapsed();
            self.demand.pages += 1;
            self.stats.loaded += 1;
            p.state = State::Device(Box::new(mesh));
            self.pages.insert(key, p);
        }
        self.stats.required_time = start.elapsed();
        Ok(())
    }

    /// Borrow a ready mesh for a normal full scene submission.
    #[must_use]
    pub fn mesh(&self, page: &MeshPage) -> Option<&Mesh> {
        match &self.pages.get(&page.key())?.state {
            State::Device(m) => Some(m),
            _ => None,
        }
    }

    fn background(&mut self, start: Instant, frame: &mut SceneFrame) -> Result<(), NativeError> {
        // BLAS sizes become known only once the visible view is recorded.
        if self.stats.loaded != 0 {
            self.make_room(0, false);
        }
        let cpu = start.elapsed();
        let limit = self.limits.frame_time;
        let mut upload = None;
        if self.stats.loaded == 0 && self.budget.can_decode(cpu, limit) {
            let mut queue: Vec<_> = self
                .pages
                .iter()
                .filter_map(|(&k, p)| p.due.map(|d| (d, p.page.bytes(), p.order, k)))
                .collect();
            queue.sort_unstable();
            let mut host = self.active_host();
            let mut busy = self
                .pages
                .values()
                .filter(|p| matches!(p.state, State::Reading(_)))
                .count();
            for (_, _, _, key) in queue {
                let Some(p) = self.pages.get(&key) else {
                    continue;
                };
                let bytes = p.page.bytes();
                if matches!(p.state, State::Queued)
                    // Leave a worker free for unexpected requests when the
                    // pool can overlap them with a speculative reader.
                    && busy < (self.limits.workers - 1).max(1)
                    && host.saturating_add(2 * bytes) <= self.limits.host_bytes
                    && self.budget.can_decode(start.elapsed(),limit)
                {
                    if self.start(key).is_err() {
                        self.stats.failed_hints += 1;
                        continue;
                    }
                    busy += 1;
                    host = self.active_host();
                    self.stats.prefetched += 1;
                    continue;
                }
                if upload.is_some()
                    || !matches!(p.state, State::Prepared(_))
                    || !self.budget.can_upload(bytes, start.elapsed(), limit)
                {
                    continue;
                }
                // Include both the device buffers and room for acceleration.
                // Check the adapter's current headroom before optional work.
                let reserve = bytes.saturating_mul(2);
                if !self.make_room(reserve, true) {
                    continue;
                }
                let mut p = self.take_request(key)?;
                let State::Prepared(decoded) = p.state else {
                    continue;
                };
                let begin = Instant::now();
                let Ok(mesh) = self.upload(*decoded) else {
                    self.stats.failed_hints += 1;
                    continue;
                };
                let job = match QueryCache::prime_page(&self.device, &mesh) {
                    Ok(job) => job,
                    Err(NativeError::Recording(_)) => {
                        self.stats.failed_hints += 1;
                        continue;
                    }
                    Err(error) => return Err(error),
                };
                frame
                    .submissions
                    .push(job.measured("Geometry prefetch", begin, 0));
                self.stats.promoted += 1;
                upload = Some((bytes, begin.elapsed()));
                p.state = State::Device(Box::new(mesh));
                self.pages.insert(key, p);
            }
        }
        self.budget.track(frame, cpu, self.demand, upload);
        if upload.is_some() {
            self.make_room(0, false);
        }
        Ok(())
    }
}

impl Renderer3D {
    /// Render resident geometry with an explicit set of streamed rigid slots.
    /// Supply all active page bindings each frame, even those that did not
    /// change. Other instances (including posed meshes) keep their normal
    /// animation and history. Initial setup and restrictions match
    /// [`Self::render_ray_meshes`]. A missing page is loaded synchronously
    /// on demand, never substituted. Optional work follows the visible frame
    /// on its queue and is included in the returned submissions.
    ///
    /// # Errors
    /// Rejects incompatible devices and placements, or any failure to load
    /// the required geometry or submit the ray frame.
    pub fn render_streamed_rays(
        &mut self,
        target: &NativeTexture,
        view: View,
        lights: &[Light],
        stream: &mut GeometryStream,
        bindings: &[(usize, &MeshPage)],
    ) -> Result<SceneFrame, NativeError> {
        if !self.context.shares_device(&stream.context) {
            return Err(invalid("foreign geometry stream"));
        }
        let start = Instant::now();
        let pages: Vec<_> = bindings.iter().map(|&(_, page)| page).collect();
        stream.require(&pages)?;
        let edits = bindings
            .iter()
            .map(|&(i, page)| {
                stream
                    .mesh(page)
                    .map(|m| (i, m))
                    .ok_or_else(|| invalid("required page unavailable"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let mut frame = self.render_ray_meshes(target, view, lights, &edits)?;
        if let Err(error) = stream.background(start, &mut frame) {
            frame.wait()?;
            return Err(error);
        }
        Ok(frame)
    }
}
