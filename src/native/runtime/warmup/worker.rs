//! Each layout publishes independently. A driver failure for a partition
//! layout must not invalidate the ordinary pipeline for the same shader.
use super::{Cache, ComputeBatch, Kernel, Manifest, Result};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    thread::JoinHandle,
};

type Queue = Arc<Mutex<VecDeque<(String, Kernel)>>>;
type Outcome<P> = (String, std::result::Result<P, String>);
#[derive(Default)]
struct Done {
    success: AtomicUsize,
    failures: AtomicUsize,
}

/// Snapshot for the active warmup. Counts include only layouts missing
/// at launch. Ready includes layouts already published for earlier draws.
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct PipelineWarmupProgress {
    pub total: usize,
    pub ready: usize,
    pub failed: usize,
    pub installed: usize,
}

pub(super) struct Worker<P> {
    pub(super) previous: BTreeSet<String>,
    pub(super) keys: BTreeSet<String>,
    pub(super) remaining: BTreeSet<String>,
    thread: JoinHandle<std::result::Result<(), String>>,
    queue: Queue,
    receiver: mpsc::Receiver<Outcome<P>>,
    ready: Cache<P>,
    errors: BTreeMap<String, String>,
    total: usize,
    done: Arc<Done>,
}

fn queue(plan: Manifest) -> VecDeque<(String, Kernel)> {
    let mut groups = plan.kernels.into_iter().collect::<VecDeque<_>>();
    if !plan.first.is_empty() {
        groups.make_contiguous().sort_by_key(|(key, k)| {
            plan.first
                .iter()
                .position(|s| key == s || &k.entry == s)
                .unwrap_or(usize::MAX)
        });
    }
    groups
}

impl<P: Send + 'static> Worker<P> {
    pub(super) fn launch(
        plan: Manifest,
        keys: BTreeSet<String>,
        compile: impl Fn(&ComputeBatch, &mut Cache<P>) -> Result<()> + Sync + Send + 'static,
    ) -> Result<Self> {
        let parallel = !plan.serial;
        let total = plan.kernels.len();
        let remaining = plan.kernels.keys().cloned().collect();
        let jobs = queue(plan);
        let slots = vec![(); jobs.len()];
        let queue = Arc::new(Mutex::new(jobs));
        let work = Arc::clone(&queue);
        let done = Arc::new(Done::default());
        let record = Arc::clone(&done);
        let (sender, receiver) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("tileink-precompile".into())
            .spawn(move || {
                super::super::program_shader::jobs::run(&slots, parallel, |()| {
                    let Some((key, kernel)) = work
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .pop_front()
                    else {
                        return Ok(());
                    };
                    let mut out = Cache::new();
                    let result = Manifest::batch([(key.clone(), kernel)])
                        .and_then(|batch| {
                            compile(&batch, &mut out)?;
                            out.remove(&key)
                                .ok_or_else(|| "incomplete pipeline compilation".into())
                        })
                        .map_err(|e| e.to_string());
                    let count = if result.is_ok() {
                        &record.success
                    } else {
                        &record.failures
                    };
                    count.fetch_add(1, Ordering::Release);
                    sender
                        .send((key, result))
                        .map_err(|_| "pipeline receiver dropped".into())
                })
                .map(|_| ())
                .map_err(|e| e.to_string())
            })?;
        Ok(Self {
            thread,
            queue,
            done,
            receiver,
            total,
            remaining,
            keys,
            previous: BTreeSet::new(),
            ready: Cache::new(),
            errors: BTreeMap::new(),
        })
    }
    pub(super) fn progress(&self) -> PipelineWarmupProgress {
        PipelineWarmupProgress {
            total: self.total,
            installed: self.total - self.remaining.len(),
            ready: self.done.success.load(Ordering::Acquire),
            failed: self.done.failures.load(Ordering::Acquire),
        }
    }
    fn receive(&mut self) -> Result<()> {
        let (key, result) = self
            .receiver
            .recv()
            .map_err(|_| "pipeline worker stopped")?;
        match result {
            Ok(state) => {
                self.ready.insert(key, state);
            }
            Err(error) => {
                self.errors.insert(key, error);
            }
        }
        Ok(())
    }
    pub(super) fn publish(
        &mut self,
        wanted: BTreeSet<String>,
        installed: &mut Cache<P>,
    ) -> Result<()> {
        // Actual use takes precedence over the initial priority. Do not
        // preempt a compile already inside the driver.
        self.queue
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .make_contiguous()
            .sort_by_key(|(key, _)| !wanted.contains(key));
        for key in &wanted {
            while !self.ready.contains_key(key) {
                if let Some(e) = self.errors.get(key) {
                    return Err(e.clone().into());
                }
                self.receive()?;
            }
        }
        // No partial publication if a requested batch failed.
        for key in wanted {
            if let Some(state) = self.ready.remove(&key) {
                self.remaining.remove(&key);
                installed.entry(key).or_insert(state);
            }
        }
        Ok(())
    }
    pub(super) fn finish(mut self) -> Result<Cache<P>> {
        while self.ready.len() + self.errors.len() < self.remaining.len() {
            if self.receive().is_err() {
                break;
            }
        }
        self.thread
            .join()
            .map_err(|_| "pipeline worker panicked")??;
        if let Some((_, error)) = self.errors.pop_first() {
            return Err(error.into());
        }
        if self.ready.len() != self.remaining.len() {
            return Err("missing pipeline results".into());
        }
        Ok(self.ready)
    }
}
impl<P> Worker<P> {
    pub(super) fn join(self) {
        drop(self.thread.join());
    }
}
