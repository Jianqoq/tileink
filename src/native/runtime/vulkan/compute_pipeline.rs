//! Buffer compute layouts and lazily cached native SPIR-V pipelines.
use super::super::{Result, pipeline_cache};
pub(super) mod cache;
mod executable;
mod object;
mod raygen;
use super::super::program_shader::{KernelExecution, dxc};
use crate::native::shaders::BindingKind;
use ash::khr::pipeline_executable_properties::Device as Probe;
use ash::vk;
use object::Objects;
use std::{collections::BTreeMap, ffi::CString, sync::Arc};
// The cache and all frames that actually bind this state share the
// allocation. Vulkan does not retain objects when recording a command.
pub type Pipeline = Arc<Handles>;

#[derive(Clone)]
pub(super) struct Programs {
    replay_descriptors: u32,
    partial_tables: bool,
    objects: Option<Arc<Objects>>,
    rays: Option<Arc<raygen::Support>>,
}
impl Programs {
    pub(super) fn new(
        enabled: super::device::Enabled,
        instance: &ash::Instance,
        physical: vk::PhysicalDevice,
        device: &ash::Device,
    ) -> Self {
        Self {
            replay_descriptors: enabled.replay_descriptors,
            partial_tables: enabled.partial_tables,
            objects: enabled
                .shader_objects
                .then(|| Arc::new(Objects::new(instance, physical, device))),
            rays: enabled
                .ray_generation
                .then(|| Arc::new(raygen::Support::new(instance, physical, device))),
        }
    }
    pub(super) fn supports_rays(&self, dims: [u32; 2]) -> bool {
        self.rays.as_ref().is_some_and(|r| r.supports(dims))
    }
}
#[allow(
    clippy::struct_field_names,
    reason = "The wrapper owns a native API handle named after its Vulkan or DX12 object kind"
)]
pub struct Handles {
    device: ash::Device,
    pub bindings: vk::DescriptorSetLayout,
    pub replay_trace: bool,
    pub partial_geometry: bool,
    pub layout: vk::PipelineLayout,
    program: Program,
    // Switching the acceleration descriptor changes the pipeline layout,
    // but does not change the compiled and validated SPIR-V module.
    ray_code: Option<Arc<dxc::Compiled>>,
}
enum Program {
    Pipeline(vk::Pipeline),
    Shader(object::Shader),
    RayGeneration(Box<raygen::Kernel>),
}
impl Handles {
    pub(super) fn ray_generation(&self) -> Option<&raygen::Kernel> {
        if let Program::RayGeneration(kernel) = &self.program {
            Some(kernel)
        } else {
            None
        }
    }
    fn bind_point(&self) -> vk::PipelineBindPoint {
        if self.ray_generation().is_some() {
            vk::PipelineBindPoint::RAY_TRACING_KHR
        } else {
            vk::PipelineBindPoint::COMPUTE
        }
    }
    pub(super) fn bind(&self, command: vk::CommandBuffer, set: vk::DescriptorSet) {
        // SAFETY: Frame retains this state through completion. The device
        // and compatible layout belong to the recording compute queue.
        unsafe {
            match &self.program {
                Program::Pipeline(p) => {
                    self.device
                        .cmd_bind_pipeline(command, vk::PipelineBindPoint::COMPUTE, *p);
                }
                Program::Shader(shader) => shader.bind(command),
                Program::RayGeneration(kernel) => {
                    self.device
                        .cmd_bind_pipeline(command, self.bind_point(), kernel.pipeline);
                }
            }
            self.device.cmd_bind_descriptor_sets(
                command,
                self.bind_point(),
                self.layout,
                0,
                &[set],
                &[],
            );
        }
    }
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
    programs: &Programs,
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
        create(device, properties, probe, programs, job)
    })
}

fn create(
    device: &ash::Device,
    properties: &vk::PhysicalDeviceProperties,
    probe: Option<&Probe>,
    programs: &Programs,
    prepared: &super::super::compute::Prepared<'_>,
) -> Result<Pipeline> {
    let partitioned = prepared.partitioned;
    let artifact = prepared.artifact();
    let ray = artifact
        .bindings
        .iter()
        .any(|b| b.kind == BindingKind::Acceleration);
    let rays = if prepared.execution == KernelExecution::RayGeneration {
        if !ray || artifact.workgroup != [8, 8, 1] {
            return Err("ray generation requires the direct Local layout".into());
        }
        Some(
            programs
                .rays
                .as_ref()
                .ok_or("ray generation unavailable on this device")?,
        )
    } else {
        None
    };
    let stage_flags = if rays.is_some() {
        vk::ShaderStageFlags::RAYGEN_KHR
    } else {
        vk::ShaderStageFlags::COMPUTE
    };
    super::limits::descriptors(artifact.bindings, &properties.limits)?;
    super::limits::workgroup(
        artifact.workgroup,
        properties.limits.max_compute_work_group_size,
        properties.limits.max_compute_work_group_invocations,
    )?;
    // SAFETY: Reflection validates layouts and shader entry; live same-device handles and creation descriptors remain owned through pipeline creation.
    unsafe {
        let hit = artifact.entry == "sampling_hit";
        let replay_trace = hit
            && rays.is_some()
            && !partitioned
            && artifact
                .bindings
                .iter()
                .map(|b| u64::from(b.count))
                .sum::<u64>()
                <= u64::from(programs.replay_descriptors);
        let geometry =
            |b: &crate::native::shaders::Binding| b.kind == BindingKind::Read && b.count > 1;
        let partial_geometry = programs.partial_tables && artifact.bindings.iter().any(geometry);
        let mut result = Handles {
            replay_trace,
            partial_geometry,
            device: device.clone(),
            bindings: vk::DescriptorSetLayout::null(),
            layout: vk::PipelineLayout::null(),
            program: Program::Pipeline(vk::Pipeline::null()),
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
                    .stage_flags(if hit {
                        stage_flags | vk::ShaderStageFlags::CLOSEST_HIT_KHR
                    } else {
                        stage_flags
                    })
            })
            .collect();
        let mut info = vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings);
        let (flags, mut late);
        if replay_trace || partial_geometry {
            let mut common = vk::DescriptorBindingFlags::empty();
            if replay_trace {
                common |= vk::DescriptorBindingFlags::UPDATE_AFTER_BIND;
                info = info.flags(vk::DescriptorSetLayoutCreateFlags::UPDATE_AFTER_BIND_POOL);
            }
            flags = artifact
                .bindings
                .iter()
                .map(|b| {
                    if partial_geometry && geometry(b) {
                        common | vk::DescriptorBindingFlags::PARTIALLY_BOUND
                    } else {
                        common
                    }
                })
                .collect::<Vec<_>>();
            late = vk::DescriptorSetLayoutBindingFlagsCreateInfo::default().binding_flags(&flags);
            info = info.push_next(&mut late);
        }
        result.bindings = device.create_descriptor_set_layout(&info, None)?;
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
        let words = if hit {
            raygen::invoke_committed(&words)?
        } else {
            words
        };
        if prepared.execution == KernelExecution::ShaderObject
            && let Some(api) = &programs.objects
        {
            // The extension requires word-aligned SPIR-V even though its
            // Rust interface accepts a byte slice. No VkPipeline is recorded
            // for this program, including during prewarm.
            let desc = vk::ShaderCreateInfoEXT::default()
                .stage(vk::ShaderStageFlags::COMPUTE)
                .code_type(vk::ShaderCodeTypeEXT::SPIRV)
                .code(bytemuck::cast_slice(&words))
                .name(&name)
                .set_layouts(std::slice::from_ref(&result.bindings));
            result.program = Program::Shader(api.load(artifact.cache_key, partitioned, desc)?);
            return Ok(Arc::new(result));
        }
        let shader = device
            .create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&words), None)?;
        let stage = vk::PipelineShaderStageCreateInfo::default()
            .stage(stage_flags)
            .module(shader)
            .name(&name);
        if let Some(api) = rays {
            // Both descriptors trace the same SPIR-V, but their set layouts differ.
            let kernel = api.load(
                device,
                properties,
                artifact.cache_key,
                partitioned,
                result.layout,
                stage,
                hit,
            );
            device.destroy_shader_module(shader, None);
            result.program = Program::RayGeneration(kernel?);
            return Ok(Arc::new(result));
        }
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
        let pipeline = cached?.0;
        result.program = Program::Pipeline(pipeline);
        if let Some(api) = probe {
            executable::report(api, pipeline, prepared.key)?;
        }
        Ok(Arc::new(result))
    }
}
impl Drop for Handles {
    fn drop(&mut self) {
        // SAFETY: This owner exclusively owns the pipeline and layouts; pending frames retain it until completion.
        unsafe {
            match &self.program {
                Program::Pipeline(p) => self.device.destroy_pipeline(*p, None),
                Program::RayGeneration(kernel) => {
                    self.device.destroy_pipeline(kernel.pipeline, None);
                }
                Program::Shader(_) => {}
            }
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
        programs: &Programs,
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
            return prepare(device, properties, probe, programs, out, batch);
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
            create(device, properties, probe, programs, job)
        })
    }
}
