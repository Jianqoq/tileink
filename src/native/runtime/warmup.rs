//! Capture immutable application kernels, never dispatches or GPU resources.
//! Only owned descriptors cross the thread boundary. The worker reconstructs
//! the usual validated preload plan and calls the normal driver cache path.
#[cfg(any(feature = "dx12", feature = "vulkan"))]
use super::program_shader;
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
};

#[cfg(test)]
mod tests;
mod worker;
pub use worker::PipelineWarmupProgress;
use worker::Worker;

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
                    #[cfg(any(feature = "dx12", feature = "vulkan"))]
                    shader_object: src.execution == program_shader::KernelExecution::ShaderObject,
                    #[cfg(any(feature = "dx12", feature = "vulkan"))]
                    ray_generation: src.execution.is_ray_generation(),
                    #[cfg(any(feature = "dx12", feature = "vulkan"))]
                    reorderable: src.execution
                        == program_shader::KernelExecution::ReorderableRayGeneration,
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
            first: Vec::new(),
            serial: false,
        })?)
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Kernel {
    // The original flag stays readable. Absence of both selects compute.
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    shader_object: bool,
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    ray_generation: bool,
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    reorderable: bool,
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
    #[serde(skip)]
    pub(super) first: Vec<String>,
    #[serde(skip)]
    pub(super) serial: bool,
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

    // An old shader-object manifest can use compute pipeline objects. A
    // ray-generation library needs a different entry point and binding table.
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub(super) fn check_ray_generation(
        &self,
        supported: bool,
        omm: bool,
        reorder: bool,
    ) -> Result<()> {
        for (key, k) in &self.kernels {
            if k.reorderable && (!k.ray_generation || !reorder) {
                return Err("incompatible reorderable ray-generation pipeline manifest".into());
            }
            if key.starts_with("omm/")
                && (!omm
                    || !k
                        .bindings
                        .iter()
                        .any(|b| b.kind == crate::ShaderBindingKind::Acceleration))
            {
                return Err("incompatible opacity micromap pipeline manifest".into());
            }
            if k.ray_generation
                && (!supported
                    || k.shader_object
                    || k.workgroup != [8, 8, 1]
                    || !k
                        .bindings
                        .iter()
                        .any(|b| b.kind == crate::ShaderBindingKind::Acceleration))
            {
                return Err("incompatible ray-generation pipeline manifest".into());
            }
        }
        Ok(())
    }

    fn batch(kernels: impl IntoIterator<Item = (String, Kernel)>) -> Result<ComputeBatch> {
        let mut batch = ComputeBatch::new();
        for (key, k) in kernels {
            let kernel = ShaderKernel::new(k.sources, &k.entry, k.workgroup, k.bindings)?;
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            let mut kernel = kernel;
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            if let crate::shared::shader::ShaderKernelCode::Source { execution, .. } =
                &mut kernel.code
            {
                use program_shader::KernelExecution;
                *execution = match (k.shader_object, k.ray_generation, k.reorderable) {
                    (false, false, false) => KernelExecution::Compute,
                    (true, false, false) => KernelExecution::ShaderObject,
                    (false, true, false) => KernelExecution::RayGeneration,
                    (false, true, true) => KernelExecution::ReorderableRayGeneration,
                    _ => return Err("ambiguous native kernel type".into()),
                };
            }
            pipeline::preload(&mut batch, &kernel, key.starts_with("ptlas/"));
            #[cfg(feature = "dx12")]
            if key.starts_with("omm/") {
                let pass = batch.preloads.last_mut().ok_or("missing OMM pipeline")?;
                // Recompute the key from the validated source. Never trust a
                // serialized program hash or mix OMM and ordinary state objects.
                pass.omm_key = Some(format!("omm/{}", pass.key()));
            }
            if batch.preloads.last().is_none_or(|p| p.key() != key) {
                return Err("pipeline manifest source or layout changed".into());
            }
        }
        Ok(batch)
    }
}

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
        compile: impl Fn(&ComputeBatch, &mut Cache<P>) -> Result<()> + Sync + Send + 'static,
    ) -> Result<usize> {
        if self.worker.is_some() {
            return Err("a pipeline warmup is already pending".into());
        }
        // One explicit scene working set is protected from idle eviction.
        // Replacing the plan releases the previous reservation.
        let keys = plan.kernels.keys().cloned().collect();
        // A stale manifest must fail even when its old key is already live.
        // Do not send installed native handles to the worker.
        Manifest::batch(
            plan.kernels
                .extract_if(.., |key, _| installed.contains_key(key)),
        )?;
        let missing = plan.kernels.len();
        if missing == 0 {
            self.keys = keys;
            return Ok(0);
        }
        let mut worker = Worker::launch(plan, keys, compile)?;
        worker.previous = std::mem::take(&mut self.keys);
        self.keys = worker.previous.union(&worker.keys).cloned().collect();
        self.worker = Some(worker);
        Ok(missing)
    }

    pub(super) const fn reserved(&self) -> &BTreeSet<String> {
        &self.keys
    }

    pub(super) fn progress(&self) -> Option<PipelineWarmupProgress> {
        self.worker.as_ref().map(Worker::progress)
    }
    pub(super) fn before(&mut self, batch: &ComputeBatch, installed: &mut Cache<P>) -> Result<()> {
        let Some(worker) = &mut self.worker else {
            return Ok(());
        };
        let wanted = batch
            .passes()
            .iter()
            .chain(&batch.preloads)
            .filter(|p| worker.remaining.contains(p.key()))
            .map(|p| p.key().to_owned())
            .collect::<BTreeSet<_>>();
        if !wanted.is_empty() {
            if wanted.len() == worker.remaining.len() {
                self.finish(installed)?;
            } else {
                worker.publish(wanted, installed)?;
            }
        }
        Ok(())
    }

    pub(super) fn finish(&mut self, installed: &mut Cache<P>) -> Result<usize> {
        let Some(mut worker) = self.worker.take() else {
            return Ok(0);
        };
        let keys = std::mem::take(&mut worker.keys);
        let previous = std::mem::take(&mut worker.previous);
        let ready = worker.finish().inspect_err(|_| self.keys = previous)?;
        self.keys = keys;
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
            worker.join();
        }
    }
}
