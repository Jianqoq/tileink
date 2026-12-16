//! Capture immutable application kernels, never dispatches or GPU resources.
//! Only owned descriptors cross the thread boundary. The worker reconstructs
//! the usual validated preload plan and calls the normal driver cache path.
use super::{
    Result,
    compute::ComputeBatch,
    program_shader::{NativeSource, pipeline},
};
use crate::{ShaderBinding, ShaderKernel, ShaderSources};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
    thread::JoinHandle,
};

#[cfg(test)]
mod tests;

type Cache<P> = BTreeMap<String, P>;
const SCHEMA: u32 = 1;

#[derive(Default)]
pub(super) struct Capture(BTreeMap<String, Rc<NativeSource>>);
impl Capture {
    pub(super) fn observe(&mut self, batch: &ComputeBatch) {
        for pass in batch.passes().iter().chain(&batch.preloads) {
            if let Some(source) = &pass.native_source
                && !self.0.contains_key(pass.key())
            {
                self.0.insert(pass.key().into(), Rc::clone(source));
            }
        }
    }

    pub(super) fn encode(self, backend: &str) -> Result<Vec<u8>> {
        let kernels = self
            .0
            .into_iter()
            .map(|(key, src)| {
                let entry = Kernel {
                    entry: src.entry.to_string(),
                    workgroup: src.workgroup,
                    sources: ShaderSources {
                        hlsl: src.hlsl.as_deref().map(String::from),
                        metal: src.metal.as_deref().map(String::from),
                    },
                    bindings: src.interface_bindings.to_vec(),
                };
                (key, entry)
            })
            .collect();
        Ok(serde_json::to_vec(&Manifest {
            schema: SCHEMA,
            backend: backend.to_owned(),
            kernels,
        })?)
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Kernel {
    sources: ShaderSources,
    entry: String,
    workgroup: [u32; 3],
    bindings: Vec<ShaderBinding>,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Manifest {
    backend: String,
    schema: u32,
    kernels: BTreeMap<String, Kernel>,
}

impl Manifest {
    pub(super) fn read(bytes: &[u8], backend: &str) -> Result<Self> {
        let plan: Self = serde_json::from_slice(bytes)?;
        if plan.schema != SCHEMA || plan.backend != backend {
            return Err("incompatible pipeline manifest".into());
        }
        Ok(plan)
    }

    pub(super) fn compatible(&self, ray: bool, partition: bool, tables: bool) -> Result<()> {
        use crate::ShaderBindingKind as K;
        for (key, kernel) in &self.kernels {
            if (!partition && key.starts_with("ptlas/"))
                || kernel.bindings.iter().any(|b| match b.kind {
                    K::Acceleration | K::GeometryTable(_) => !ray,
                    K::TextureTable(_) => !tables,
                    _ => false,
                })
            {
                return Err("pipeline manifest requires unavailable device features".into());
            }
        }
        Ok(())
    }

    fn batch(self) -> Result<ComputeBatch> {
        let mut batch = ComputeBatch::new();
        for (key, k) in self.kernels {
            let kernel = ShaderKernel::new(k.sources, &k.entry, k.workgroup, k.bindings)?;
            pipeline::preload(&mut batch, &kernel, key.starts_with("ptlas/"));
            if batch.preloads.last().is_none_or(|p| p.key() != key) {
                return Err("pipeline manifest source or layout changed".into());
            }
        }
        Ok(batch)
    }
}

type Worker<P> = JoinHandle<std::result::Result<Cache<P>, String>>;

pub(super) struct Warmup<P> {
    keys: BTreeSet<String>,
    worker: Option<Worker<P>>,
}

impl<P> Default for Warmup<P> {
    fn default() -> Self {
        Self {
            keys: BTreeSet::new(),
            worker: None,
        }
    }
}

impl<P: Send + 'static> Warmup<P> {
    pub(super) fn start(
        &mut self,
        mut plan: Manifest,
        installed: &Cache<P>,
        compile: impl FnOnce(&ComputeBatch, &mut Cache<P>) -> Result<()> + Send + 'static,
    ) -> Result<usize> {
        if self.worker.is_some() {
            return Err("a pipeline warmup is already pending".into());
        }
        // One explicit scene working set is protected from idle eviction.
        // Replacing the plan releases the previous reservation.
        let keys = plan.kernels.keys().cloned().collect();
        plan.kernels.retain(|key, _| !installed.contains_key(key));
        let missing = plan.kernels.len();
        if missing == 0 {
            self.keys = keys;
            return Ok(0);
        }
        let worker = std::thread::Builder::new()
            .name("tileink-precompile".into())
            .spawn(move || {
                let mut out = Cache::new();
                let batch = plan.batch().map_err(|e| e.to_string())?;
                compile(&batch, &mut out).map_err(|e| e.to_string())?;
                Ok(out)
            })?;
        self.worker = Some(worker);
        self.keys = keys;
        Ok(missing)
    }

    pub(super) const fn reserved(&self) -> &BTreeSet<String> {
        &self.keys
    }

    pub(super) fn before(&mut self, batch: &ComputeBatch, installed: &mut Cache<P>) -> Result<()> {
        if self.worker.is_some()
            && batch
                .passes()
                .iter()
                .chain(&batch.preloads)
                .any(|p| self.keys.contains(p.key()) && !installed.contains_key(p.key()))
        {
            self.finish(installed)?;
        }
        Ok(())
    }

    pub(super) fn finish(&mut self, installed: &mut Cache<P>) -> Result<usize> {
        let Some(worker) = self.worker.take() else {
            return Ok(0);
        };
        let ready = worker
            .join()
            .unwrap_or_else(|_| Err("pipeline worker panicked".into()))
            .inspect_err(|_| self.keys.clear())?;
        let before = installed.len();
        // Never replace a live layout referenced by pending command buffers.
        for (key, state) in ready {
            installed.entry(key).or_insert(state);
        }
        Ok(installed.len() - before)
    }
}

impl<P> Drop for Warmup<P> {
    fn drop(&mut self) {
        // Vulkan Device is a borrowed handle. Both device owners explicitly
        // drop this job before releasing their device, even on failed submits.
        if let Some(worker) = self.worker.take() {
            drop(worker.join());
        }
    }
}
