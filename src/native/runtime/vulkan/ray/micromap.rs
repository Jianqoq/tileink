//! Immutable opacity index and map for one posed BLAS. All refits keep
//! both buffers alive. The first build and the BLAS share the same queue.
use super::super::upload::Upload;
use super::{Arena, M, Rc, Result, U, Vulkan, khr, vk};
use crate::native::runtime::ray::opacity::{Cutout, LEVEL, MAP_BYTES};
use ash::ext::opacity_micromap::Device;
pub(super) struct Mask {
    api: Device,
    handle: vk::MicromapEXT,
    buffers: [Arena; 3],
    _uses: Box<vk::MicromapUsageEXT>,
    bake: vk::MicromapUsageEXT,
    data: u64,
    scratch: u64,
    cluster_addresses: [u64; 2],
    table: u64,
    pub(super) desc: vk::AccelerationStructureTrianglesOpacityMicromapEXT<'static>,
}
impl Drop for Mask {
    fn drop(&mut self) {
        // SAFETY: the last owning level has been retired and destroyed.
        unsafe {
            (self.api.fp().destroy_micromap_ext)(self.api.device(), self.handle, std::ptr::null());
        }
    }
}
impl Mask {
    pub(super) fn new(
        v: &Vulkan,
        cutout: &Cutout,
        count: u32,
        order: Option<&[u8]>,
    ) -> Result<Rc<Self>> {
        let (data, indices) = cutout.bake_ordered(count, order);
        let maps = (data.len() / MAP_BYTES) as u32;
        let format = vk::OpacityMicromapFormatEXT::TYPE_4_STATE.as_raw() as u32;
        // VkMicromapTriangleEXT packs the subdivision and format as two u16s.
        let tri: Vec<[u32; 2]> = (0..maps)
            .map(|j| [j * MAP_BYTES as u32, LEVEL | (format << 16)])
            .collect();
        let indices = bytemuck::cast_slice::<_, u8>(&indices);
        let triangles = bytemuck::cast_slice::<_, u8>(&tri);
        let table_offset = (data.len() + indices.len()).next_multiple_of(256);
        let api = Device::new(&v.instance, &v.device);
        let addresses = khr::buffer_device_address::Device::new(&v.instance, &v.device);
        let addr = |b: &Arena| {
            // SAFETY: each arena below is a single device-address buffer.
            unsafe {
                addresses.get_buffer_device_address(
                    &vk::BufferDeviceAddressInfo::default().buffer(b.buffers[0]),
                )
            }
        };
        let arena = |size, usage, flags| {
            Arena::new(
                &v.device,
                &v.memory,
                &[size],
                U::SHADER_DEVICE_ADDRESS | usage,
                flags,
            )
        };
        let inputs = arena(
            (255 + table_offset + triangles.len()) as u64,
            U::MICROMAP_BUILD_INPUT_READ_ONLY_EXT
                | U::ACCELERATION_STRUCTURE_BUILD_INPUT_READ_ONLY_KHR,
            M::HOST_VISIBLE | M::HOST_COHERENT,
        )?;
        // Align the actual device addresses even on a host-visible heap
        // with small buffer alignment. All three spans share one allocation.
        let base = addr(&inputs);
        let padding = [0u8; 256];
        let mut raw = Upload::new();
        raw.push(&padding[..(base.wrapping_neg() & 255) as usize], 1)?;
        let dt = raw.push(&data, 1)?;
        let idx = raw.push(indices, 1)?;
        raw.push(&padding[..table_offset - data.len() - indices.len()], 1)?;
        let arr = raw.push(triangles, 1)?;
        inputs.write(&raw)?;
        let bake = vk::MicromapUsageEXT {
            count: maps,
            subdivision_level: LEVEL,
            format,
        };
        let mut sizes = vk::MicromapBuildSizesInfoEXT::default();
        let init = vk::MicromapBuildInfoEXT::default().usage_counts(std::slice::from_ref(&bake));
        // SAFETY: the feature and subdivision limit were checked at device creation.
        unsafe {
            (api.fp().get_micromap_build_sizes_ext)(
                api.device(),
                vk::AccelerationStructureBuildTypeKHR::DEVICE,
                &raw const init,
                &raw mut sizes,
            );
        };

        let dst = arena(
            sizes.micromap_size,
            U::MICROMAP_STORAGE_EXT,
            M::DEVICE_LOCAL,
        )?;
        let tmp = arena(
            sizes.build_scratch_size.max(256) + 255,
            U::STORAGE_BUFFER,
            M::DEVICE_LOCAL,
        )?;
        let scratch = (addr(&tmp) + 255) & !255;
        let create = vk::MicromapCreateInfoEXT::default()
            .buffer(dst.buffers[0])
            .size(sizes.micromap_size);
        let mut handle = vk::MicromapEXT::null();
        // SAFETY: the private storage arena matches the queried size and device.
        unsafe {
            (api.fp().create_micromap_ext)(
                api.device(),
                &raw const create,
                std::ptr::null(),
                &raw mut handle,
            )
            .result()?;
        }
        // Keep usage data at a stable address for prebuild, recording and refits.
        let uses = Box::new(vk::MicromapUsageEXT { count, ..bake });
        let mut desc = vk::AccelerationStructureTrianglesOpacityMicromapEXT::default()
            .index_type(vk::IndexType::UINT16)
            .index_stride(2)
            .index_buffer(vk::DeviceOrHostAddressConstKHR {
                device_address: base + idx as u64,
            })
            .micromap(handle);
        desc.usage_counts_count = 1;
        desc.p_usage_counts = &raw const *uses;
        Ok(Rc::new(Self {
            api,
            handle,
            cluster_addresses: [addr(&dst), base + idx as u64],
            buffers: [inputs, dst, tmp],
            _uses: uses,
            bake,
            data: base + dt as u64,
            scratch,
            table: base + arr as u64,
            desc,
        }))
    }
    pub(super) const fn addresses(&self) -> [u64; 2] {
        self.cluster_addresses
    }
    pub(super) fn bytes(&self) -> u64 {
        self.buffers.iter().map(|b| b.capacities[0]).sum()
    }
    pub(super) fn record(&self, dev: &ash::Device, cmd: vk::CommandBuffer) {
        let job = vk::MicromapBuildInfoEXT::default()
            .usage_counts(std::slice::from_ref(&self.bake))
            .dst_micromap(self.handle)
            .data(vk::DeviceOrHostAddressConstKHR {
                device_address: self.data,
            })
            .scratch_data(vk::DeviceOrHostAddressKHR {
                device_address: self.scratch,
            })
            .triangle_array(vk::DeviceOrHostAddressConstKHR {
                device_address: self.table,
            })
            .triangle_array_stride(8);
        let ready = vk::MemoryBarrier::default()
            .src_access_mask(vk::AccessFlags::MEMORY_WRITE)
            .dst_access_mask(vk::AccessFlags::MEMORY_READ);
        // SAFETY: command recording retains the referenced buffers through
        // submission. The barrier orders the micromap build before the BLAS reads it.
        unsafe {
            (self.api.fp().cmd_build_micromaps_ext)(cmd, 1, &raw const job);
            dev.cmd_pipeline_barrier(
                cmd,
                vk::PipelineStageFlags::ALL_COMMANDS,
                vk::PipelineStageFlags::ALL_COMMANDS,
                vk::DependencyFlags::empty(),
                &[ready],
                &[],
                &[],
            );
        }
    }
}
