//! Standalone compute shaders have a binary format distinct from `VkPipelineCache`.
use super::{Result, pipeline_cache};
use ash::vk;
use std::{cell::RefCell, io, sync::Arc};

pub(in crate::native::runtime::vulkan) struct Objects {
    api: ash::ext::shader_object::Device,
    uuid: [u8; vk::UUID_SIZE],
    version: u32,
}

pub(super) struct Shader {
    owner: Arc<Objects>,
    handle: vk::ShaderEXT,
}

impl Objects {
    pub(in crate::native::runtime::vulkan) fn new(
        instance: &ash::Instance,
        physical: vk::PhysicalDevice,
        device: &ash::Device,
    ) -> Self {
        let mut props = vk::PhysicalDeviceShaderObjectPropertiesEXT::default();
        // SAFETY: The physical device belongs to this instance and the
        // extension was explicitly enabled on its logical device.
        unsafe {
            instance.get_physical_device_properties2(
                physical,
                &mut vk::PhysicalDeviceProperties2::default().push_next(&mut props),
            );
        }
        Self {
            api: ash::ext::shader_object::Device::new(instance, device),
            uuid: props.shader_binary_uuid,
            version: props.shader_binary_version,
        }
    }

    fn create(
        self: &Arc<Self>,
        desc: vk::ShaderCreateInfoEXT<'_>,
    ) -> std::result::Result<Shader, vk::Result> {
        // SAFETY: This is one compute stage with live layout, name and
        // properly aligned code. Clean up any partial output on failure.
        unsafe {
            match self.api.create_shaders(&[desc], None) {
                Ok(shaders) => Ok(Shader {
                    owner: Arc::clone(self),
                    handle: shaders[0],
                }),
                Err((partial, error)) => {
                    for s in partial {
                        self.api.destroy_shader(s, None);
                    }
                    Err(error)
                }
            }
        }
    }

    pub(super) fn load(
        self: &Arc<Self>,
        key: &str,
        partitioned: bool,
        desc: vk::ShaderCreateInfoEXT<'_>,
    ) -> Result<Shader> {
        let identity = serde_json::to_vec(&(self.uuid, self.version, partitioned))?;
        let shader = RefCell::new(None);
        pipeline_cache::load_or_create_for_layout(
            &identity,
            key,
            b"vulkan-compute-shader-object-v1",
            |bytes| {
                // Both directions of shader binary I/O require 16 byte alignment.
                let mut storage = vec![0_u128; bytes.len().div_ceil(16)];
                let aligned = &mut bytemuck::cast_slice_mut(&mut storage)[..bytes.len()];
                aligned.copy_from_slice(bytes);
                let binary = desc.code_type(vk::ShaderCodeTypeEXT::BINARY).code(aligned);
                match self.create(binary) {
                    Ok(s) => {
                        shader.replace(Some(s));
                        Ok(true)
                    }
                    Err(vk::Result::INCOMPATIBLE_SHADER_BINARY_EXT) => Ok(false),
                    Err(e) => Err(io::Error::other(e)),
                }
            },
            || {
                let s = self.create(desc).map_err(io::Error::other)?;
                let bytes = s.binary().map_err(io::Error::other)?;
                shader.replace(Some(s));
                Ok(bytes)
            },
        )?;
        shader
            .into_inner()
            .ok_or_else(|| "missing Vulkan compute shader".into())
    }
}

impl Shader {
    pub(super) fn bind(&self, command: vk::CommandBuffer) {
        // SAFETY: The recording frame owns the shader until its fence signals.
        unsafe {
            self.owner.api.cmd_bind_shaders(
                command,
                &[vk::ShaderStageFlags::COMPUTE],
                &[self.handle],
            );
        }
    }

    fn binary(&self) -> std::result::Result<Vec<u8>, vk::Result> {
        let api = &self.owner.api;
        let get = api.fp().get_shader_binary_data_ext;
        let mut len = 0;
        // SAFETY: Query the size, then fill aligned storage for this live
        // shader. The device cannot write more than the supplied capacity.
        unsafe {
            get(
                api.device(),
                self.handle,
                &raw mut len,
                std::ptr::null_mut(),
            )
            .result()?;
            let mut storage = vec![0_u128; len.div_ceil(16)];
            get(
                api.device(),
                self.handle,
                &raw mut len,
                storage.as_mut_ptr().cast(),
            )
            .result()?;
            Ok(bytemuck::cast_slice(&storage)[..len].to_vec())
        }
    }
}
impl Drop for Shader {
    fn drop(&mut self) {
        // SAFETY: Shared frame and prewarm references have retired.
        unsafe {
            self.owner.api.destroy_shader(self.handle, None);
        }
    }
}
