//! Prepare immutable shader descriptors for independent CPU compilation.
//! Only the submitting thread owns the pipeline map and records commands.
use super::super::program_shader::dxc::{self, Compiled};
use super::{ComputeBatch, Pass, Result};
use crate::native::shaders::ShaderArtifact;
use std::{
    collections::{BTreeMap, BTreeSet, btree_map::Entry},
    sync::Arc,
};

/// A cached pipeline may be evicted while this command list is queued.
/// Acquire a strong frame reference before binding the cached object.
pub(in crate::native::runtime) fn retain_pipeline<'a, P: Clone>(
    frame: &mut Vec<P>,
    cache: &'a BTreeMap<String, P>,
    key: &str,
) -> &'a P {
    let pipeline = &cache[key];
    frame.push(pipeline.clone());
    pipeline
}

pub(in crate::native::runtime) struct Prepared<'a> {
    #[cfg(feature = "vulkan")]
    pub(in crate::native::runtime) vulkan: super::super::program_shader::VulkanProgram,
    #[cfg(feature = "dx12")]
    pub(in crate::native::runtime) omm: bool,
    pub(in crate::native::runtime) key: &'a str,
    #[cfg(feature = "vulkan")]
    pub(in crate::native::runtime) partitioned: bool,
    template: ShaderArtifact<'a>,
    pub(in crate::native::runtime) code: Option<Arc<Compiled>>,
}

impl Prepared<'_> {
    pub(in crate::native::runtime) fn artifact(&self) -> ShaderArtifact<'_> {
        self.code
            .as_ref()
            .map_or(self.template, |code| ShaderArtifact {
                bytes: &code.bytes,
                cache_key: &code.key,
                ..self.template
            })
    }

    /// Install only complete batches. Unpublished driver objects are dropped
    /// on failure, before resource acquisition or command recording begins.
    pub(in crate::native::runtime) fn install<P: Send>(
        pending: &[Self],
        pipelines: &mut BTreeMap<String, P>,
        parallel: bool,
        build: impl Fn(&Self) -> Result<P> + Sync,
    ) -> Result<()> {
        let states = super::super::program_shader::jobs::run(pending, parallel, build)?;
        for (job, state) in pending.iter().zip(states) {
            pipelines.insert(job.key.to_owned(), state);
        }
        Ok(())
    }
}

impl ComputeBatch {
    /// Recorded frames retain the layouts they bind until retirement.
    /// Removing a lookup never invalidates work still executing on either queue.
    pub(in crate::native::runtime) fn trim_pipelines<P>(
        &self,
        pipelines: &mut BTreeMap<String, P>,
        reserved: &BTreeSet<String>,
    ) {
        const LIMIT: usize = 128;
        let dynamic = |key: &str| {
            key.strip_prefix("ptlas/")
                .or_else(|| key.strip_prefix("omm/"))
                .unwrap_or(key)
                .starts_with("program:")
                && !reserved.contains(key)
        };
        if pipelines.len() < LIMIT
            || pipelines
                .keys()
                .filter(|key| dynamic(key))
                .take(LIMIT)
                .count()
                < LIMIT
        {
            return;
        }
        let active: BTreeSet<_> = self
            .passes
            .iter()
            .chain(&self.preloads)
            .map(Pass::key)
            .collect();
        pipelines.retain(|key, _| !dynamic(key) || active.contains(key.as_str()));
    }

    /// Deduplicate state by native layout, but bytecode by source. In particular
    /// Vulkan's two acceleration descriptor types use the same SPIR-V module.
    pub(in crate::native::runtime) fn prepare_pipelines<P>(
        &self,
        pipelines: &BTreeMap<String, P>,
        format: &'static str,
        reusable: impl Fn(&Pass) -> Option<Arc<Compiled>>,
    ) -> Result<Vec<Prepared<'_>>> {
        let mut layouts = BTreeSet::new();
        let mut modules = BTreeMap::new();
        let mut sources = Vec::new();
        let mut pending = Vec::new();
        for pass in self.passes.iter().chain(&self.preloads) {
            if pipelines.contains_key(pass.key()) || !layouts.insert(pass.key()) {
                continue;
            }
            pending.push(pass);
            if let Some(source) = &pass.native_source
                && let Entry::Vacant(slot) = modules.entry(source.key.as_str())
            {
                let code = reusable(pass);
                if code.is_none() {
                    sources.push(source.as_ref());
                }
                slot.insert(code);
            }
        }
        let compiled = dxc::compile_batch(&sources, format)?;
        for (source, code) in sources.into_iter().zip(compiled) {
            modules.insert(source.key.as_str(), Some(Arc::new(code)));
        }
        pending
            .into_iter()
            .map(|pass| {
                let (template, code) = if let Some(source) = &pass.native_source {
                    let code = modules[source.key.as_str()]
                        .clone()
                        .ok_or("missing compiled shader")?;
                    (
                        ShaderArtifact {
                            format,
                            ..pass.artifact()
                        },
                        Some(code),
                    )
                } else {
                    let builtin = crate::NATIVE_SHADER_ARTIFACTS
                        .iter()
                        .find(|a| {
                            a.format == format && a.entry == pass.entry() && !a.bindings.is_empty()
                        })
                        .ok_or("missing native compute artifact")?;
                    (*builtin, None)
                };
                Ok(Prepared {
                    key: pass.key(),
                    #[cfg(feature = "dx12")]
                    omm: pass.omm_key.is_some(),
                    #[cfg(feature = "vulkan")]
                    vulkan: pass
                        .native_source
                        .as_ref()
                        .map(|s| s.vulkan)
                        .unwrap_or_default(),
                    template,
                    code,
                    #[cfg(feature = "vulkan")]
                    partitioned: pass.partition_key.is_some(),
                })
            })
            .collect()
    }
}
