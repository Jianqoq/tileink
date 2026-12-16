//! Buffer compute layouts and lazily cached native SPIR-V pipelines.
use super::super::{Result, pipeline_cache};
pub(super) mod cache;
use super::super::program_shader::dxc;
use crate::native::shaders::BindingKind;
use ash::vk;
use std::{collections::BTreeMap, ffi::CString, sync::Arc};

#[allow(
    clippy::struct_field_names,
    reason = "The wrapper owns a native API handle named after its Vulkan or DX12 object kind"
)]
pub struct Pipeline {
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
pub fn ensure(
    device: &ash::Device,
    properties: &vk::PhysicalDeviceProperties,
    pipelines: &mut BTreeMap<String, Pipeline>,
    pass: &crate::native::runtime::compute::Pass,
    resources: &[crate::native::runtime::compute::Resource],
) -> Result<()> {
    use crate::native::runtime::compute::Resource;
    let partitioned = pass.partition_key.is_some();
    ensure_variant(device, properties, pipelines, pass, pass.key(), partitioned)?;
    // Vulkan assigns different descriptor types to PTLAS and TLAS. Prepare
    // the second layout on entry to automatic animation, reusing the SPIR-V.
    if partitioned
        && let Some(source) = &pass.native_source
        && !pipelines.contains_key(&source.key)
        && pass.bindings.iter().any(|(_, id)| {
            matches!(&resources[id.index()], Resource::Acceleration(m)
                if m.native.ops().is_some_and(|ops| ops.switchable))
        })
    {
        ensure_variant(device, properties, pipelines, pass, &source.key, false)?;
    }
    Ok(())
}
fn ensure_variant(
    device: &ash::Device,
    properties: &vk::PhysicalDeviceProperties,
    pipelines: &mut BTreeMap<String, Pipeline>,
    pass: &crate::native::runtime::compute::Pass,
    pipeline_key: &str,
    partitioned: bool,
) -> Result<()> {
    let entry = pass.entry();
    if pipelines.contains_key(pipeline_key) {
        return Ok(());
    }
    let artifact = if pass.native_source.is_some() {
        pass.artifact()
    } else {
        crate::NATIVE_SHADER_ARTIFACTS
            .iter()
            .find(|a| a.format == "spirv" && a.entry == entry && !a.bindings.is_empty())
            .ok_or("missing native SPIR-V compute artifact")?
            .to_owned()
    };
    let ray = artifact
        .bindings
        .iter()
        .any(|b| b.kind == BindingKind::Acceleration);
    let compiled = if let Some(source) = &pass.native_source {
        let other = if !ray {
            None
        } else if partitioned {
            pipelines.get(&source.key)
        } else {
            pipelines.get(&format!("ptlas/{}", source.key))
        };
        Some(
            match other.and_then(|pipeline| pipeline.ray_code.as_ref()) {
                Some(code) => Arc::clone(code),
                None => Arc::new(dxc::compile(source, "spirv")?),
            },
        )
    } else {
        None
    };
    let (bytes, key) = compiled
        .as_ref()
        .map_or((artifact.bytes, artifact.cache_key), |s| {
            (s.bytes.as_slice(), s.key.as_str())
        });
    super::limits::descriptors(artifact.bindings, &properties.limits)?;
    super::limits::workgroup(
        artifact.workgroup,
        properties.limits.max_compute_work_group_size,
        properties.limits.max_compute_work_group_invocations,
    )?;
    // SAFETY: Reflection validates layouts and shader entry; live same-device handles and creation descriptors remain owned through pipeline creation.
    unsafe {
        let mut result = Pipeline {
            device: device.clone(),
            bindings: vk::DescriptorSetLayout::null(),
            layout: vk::PipelineLayout::null(),
            pipeline: vk::Pipeline::null(),
            ray_code: if ray { compiled.clone() } else { None },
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
        let name = CString::new(entry)?;
        let words: Vec<_> = bytes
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
            key,
            if partitioned {
                b"native-compute-ptlas-table-v1"
            } else {
                b"native-compute-buffer-table-v1"
            },
            |cache| {
                device.create_compute_pipelines(
                    cache,
                    &[vk::ComputePipelineCreateInfo::default()
                        .stage(stage)
                        .layout(result.layout)],
                    None,
                )
            },
        );
        device.destroy_shader_module(shader, None);
        result.pipeline = cached?.0;
        pipelines.insert(pipeline_key.to_owned(), result);
        Ok(())
    }
}
impl Drop for Pipeline {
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
