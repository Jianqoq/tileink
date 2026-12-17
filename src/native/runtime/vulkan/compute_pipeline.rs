//! Buffer compute layouts and lazily cached native SPIR-V pipelines.
use super::super::{Result, pipeline_cache};
pub(super) mod cache;
mod executable;
use super::super::program_shader::dxc;
use crate::native::shaders::BindingKind;
use ash::khr::pipeline_executable_properties::Device as Probe;
use ash::vk;
use std::{collections::BTreeMap, ffi::CString, sync::Arc};
// The cache and all frames that actually bind this state share the
// allocation. Vulkan does not retain objects when recording a command.
pub type Pipeline = Arc<Handles>;
#[allow(
    clippy::struct_field_names,
    reason = "The wrapper owns a native API handle named after its Vulkan or DX12 object kind"
)]
pub struct Handles {
    device: ash::Device,
    pub bindings: vk::DescriptorSetLayout,
    pub layout: vk::PipelineLayout,
    pub pipeline: vk::Pipeline,
    // Switching the acceleration descriptor changes the pipeline layout,
    // but does not change the compiled and validated SPIR-V module.
    ray_code: Option<Arc<dxc::Compiled>>,
}
pub const fn descriptor(kind: BindingKind) -> vk::DescriptorType {
    match kind {
        BindingKind::Sampler => vk::DescriptorType::SAMPLER,
        BindingKind::Acceleration => vk::DescriptorType::ACCELERATION_STRUCTURE_KHR,
        BindingKind::Uniform => vk::DescriptorType::UNIFORM_BUFFER,
        BindingKind::Texture | BindingKind::TextureArray | BindingKind::TextureTable => {
            vk::DescriptorType::SAMPLED_IMAGE
        }
        BindingKind::TextureWrite | BindingKind::TextureReadWrite => {
            vk::DescriptorType::STORAGE_IMAGE
        }
        BindingKind::Read | BindingKind::Write => vk::DescriptorType::STORAGE_BUFFER,
    }
}
pub fn prepare(
    device: &ash::Device,
    properties: &vk::PhysicalDeviceProperties,
    probe: Option<&Probe>,
    pipelines: &mut BTreeMap<String, Pipeline>,
    batch: &super::super::compute::ComputeBatch,
) -> Result<()> {
    let pending = batch.prepare_pipelines(pipelines, "spirv", |pass| {
        let source = pass.native_source.as_ref()?;
        if !source
            .bindings
            .iter()
            .any(|b| b.kind == BindingKind::Acceleration)
        {
            return None;
        }
        let other = if pass.partition_key.is_some() {
            pipelines.get(&source.key)
        } else {
            pipelines.get(&format!("ptlas/{}", source.key))
        }?;
        other.ray_code.clone()
    })?;
    // Each worker owns its layouts, shader module and pipeline cache.
    super::super::compute::Prepared::install(&pending, pipelines, true, |job| {
        create(device, properties, probe, job)
    })
}

fn create(
    device: &ash::Device,
    properties: &vk::PhysicalDeviceProperties,
    probe: Option<&Probe>,
    prepared: &super::super::compute::Prepared<'_>,
) -> Result<Pipeline> {
    let partitioned = prepared.partitioned;
    let artifact = prepared.artifact();
    let ray = artifact
        .bindings
        .iter()
        .any(|b| b.kind == BindingKind::Acceleration);
    super::limits::descriptors(artifact.bindings, &properties.limits)?;
    super::limits::workgroup(
        artifact.workgroup,
        properties.limits.max_compute_work_group_size,
        properties.limits.max_compute_work_group_invocations,
    )?;
    // SAFETY: Reflection validates layouts and shader entry; live same-device handles and creation descriptors remain owned through pipeline creation.
    unsafe {
        let mut result = Handles {
            device: device.clone(),
            bindings: vk::DescriptorSetLayout::null(),
            layout: vk::PipelineLayout::null(),
            pipeline: vk::Pipeline::null(),
            ray_code: if ray { prepared.code.clone() } else { None },
        };
        let bindings: Vec<_> = artifact
            .bindings
            .iter()
            .map(|b| {
                vk::DescriptorSetLayoutBinding::default()
                    .binding(b.slot)
                    .descriptor_type(if b.kind == BindingKind::Acceleration && partitioned {
                        super::ray::partition::TYPE
                    } else {
                        descriptor(b.kind)
                    })
                    .descriptor_count(b.count)
                    .stage_flags(vk::ShaderStageFlags::COMPUTE)
            })
            .collect();
        result.bindings = device.create_descriptor_set_layout(
            &vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings),
            None,
        )?;
        result.layout = device.create_pipeline_layout(
            &vk::PipelineLayoutCreateInfo::default().set_layouts(&[result.bindings]),
            None,
        )?;
        let name = CString::new(artifact.entry)?;
        let words: Vec<_> = artifact
            .bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&b| u32::from_le_bytes(b))
            .collect();
        let shader = device
            .create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&words), None)?;
        let stage = vk::PipelineShaderStageCreateInfo::default()
            .stage(vk::ShaderStageFlags::COMPUTE)
            .module(shader)
            .name(&name);
        let cached = cache::create(
            device,
            properties,
            artifact.cache_key,
            if partitioned {
                b"native-compute-ptlas-table-v1"
            } else {
                b"native-compute-buffer-table-v1"
            },
            |cache| {
                device.create_compute_pipelines(
                    cache,
                    &[vk::ComputePipelineCreateInfo::default()
                        .flags(if probe.is_some() {
                            vk::PipelineCreateFlags::CAPTURE_STATISTICS_KHR
                        } else {
                            vk::PipelineCreateFlags::empty()
                        })
                        .stage(stage)
                        .layout(result.layout)],
                    None,
                )
            },
        );
        device.destroy_shader_module(shader, None);
        result.pipeline = cached?.0;
        if let Some(api) = probe {
            executable::report(api, result.pipeline, prepared.key)?;
        }
        Ok(Arc::new(result))
    }
}
impl Drop for Handles {
    fn drop(&mut self) {
        // SAFETY: This owner exclusively owns the pipeline and layouts; pending frames retain it until completion.
        unsafe {
            self.device.destroy_pipeline(self.pipeline, None);
            self.device.destroy_pipeline_layout(self.layout, None);
            self.device
                .destroy_descriptor_set_layout(self.bindings, None);
        }
    }
}

// A prewarm can depend on either acceleration layout first. Synchronize
// only the DXC work. Driver layout creation and publication stay separate.
type SharedCode = Arc<std::sync::OnceLock<std::result::Result<Arc<dxc::Compiled>, String>>>;
#[derive(Default)]
pub(super) struct Modules(std::sync::Mutex<BTreeMap<String, SharedCode>>);
impl Modules {
    pub(super) fn warm(
        &self,
        device: &ash::Device,
        properties: &vk::PhysicalDeviceProperties,
        probe: Option<&Probe>,
        out: &mut BTreeMap<String, Pipeline>,
        batch: &super::super::compute::ComputeBatch,
    ) -> Result<()> {
        let Some(src) = batch
            .preloads
            .first()
            .and_then(|p| p.native_source.as_ref())
            .filter(|s| {
                s.bindings
                    .iter()
                    .any(|b| b.kind == BindingKind::Acceleration)
            })
        else {
            return prepare(device, properties, probe, out, batch);
        };
        let slot = Arc::clone(
            self.0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .entry(src.key.clone())
                .or_default(),
        );
        let code = slot
            .get_or_init(|| {
                dxc::compile_batch(&[src], "spirv")
                    .and_then(|mut c| c.pop().map(Arc::new).ok_or_else(|| "missing module".into()))
                    .map_err(|e| e.to_string())
            })
            .as_ref()
            .map_err(String::clone)?;
        let pending = batch.prepare_pipelines(out, "spirv", |_| Some(Arc::clone(code)))?;
        super::super::compute::Prepared::install(&pending, out, false, |job| {
            create(device, properties, probe, job)
        })
    }
}
