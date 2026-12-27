//! Obtain post-build size hints in bulk. Read only the small hint buffer
//! on retirement. Geometry and compact copies never leave the device.
use super::*;
pub(super) struct Report {
    slots: Vec<usize>,
    sizes: ID3D12Resource,
    readback: ID3D12Resource,
}
impl Report {
    pub(super) fn new(device: &ID3D12Device, slots: Vec<usize>) -> Result<Option<Self>> {
        if slots.is_empty() {
            return Ok(None);
        }
        let len = slots.len() * 8;
        let sizes = buffer::create(
            device,
            len,
            D3D12_HEAP_TYPE_DEFAULT,
            D3D12_RESOURCE_STATE_COMMON,
            D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
            None,
        )?;
        let readback = buffer::create(
            device,
            len,
            D3D12_HEAP_TYPE_READBACK,
            D3D12_RESOURCE_STATE_COPY_DEST,
            D3D12_RESOURCE_FLAG_NONE,
            None,
        )?;
        Ok(Some(Self {
            slots,
            sizes,
            readback,
        }))
    }
}
impl Storage {
    pub(super) fn compact_commands(
        &self,
        list: &ID3D12GraphicsCommandList,
        dxr: &ID3D12GraphicsCommandList4,
    ) {
        for (slot, src) in self.compact.borrow().iter() {
            let dst = &self.bottom[*slot].handle;
            // SAFETY: sources were built with ALLOW_COMPACTION, destination
            // sizes came from the completed post-build query for that exact BLAS.
            unsafe {
                dxr.CopyRaytracingAccelerationStructure(
                    dst.GetGPUVirtualAddress(),
                    src.handle.GetGPUVirtualAddress(),
                    D3D12_RAYTRACING_ACCELERATION_STRUCTURE_COPY_MODE_COMPACT,
                );
            }
            buffer::uav_barrier(list, dst);
        }
        let report = self.report.borrow();
        let Some(r) = report.as_ref() else {
            return;
        };
        buffer::transition(
            list,
            &r.sizes,
            D3D12_RESOURCE_STATE_COMMON,
            D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
        );
        // SAFETY: one 64-bit compact size per source. All resources stay
        // retained by Storage until the submission fence has completed.
        unsafe {
            let addresses: Vec<_> = r
                .slots
                .iter()
                .map(|&i| self.bottom[i].handle.GetGPUVirtualAddress())
                .collect();
            dxr.EmitRaytracingAccelerationStructurePostbuildInfo(
                &D3D12_RAYTRACING_ACCELERATION_STRUCTURE_POSTBUILD_INFO_DESC {
                    DestBuffer: r.sizes.GetGPUVirtualAddress(),
                    InfoType: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_POSTBUILD_INFO_COMPACTED_SIZE,
                },
                &addresses,
            );
            buffer::transition(
                list,
                &r.sizes,
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                D3D12_RESOURCE_STATE_COPY_SOURCE,
            );
            list.CopyResource(&r.readback, &r.sizes);
        }
    }
    pub(in crate::native::runtime::dx12) fn retire(&self) -> Result<()> {
        self.release_cluster_positions();
        self.compact.borrow_mut().clear();
        if let Some(r) = self.report.take() {
            let bytes = buffer::read(&r.readback, r.slots.len() * 8)?;
            for (&slot, &n) in r.slots.iter().zip(bytes.as_chunks::<8>().0) {
                self.bottom[slot]
                    .compact_size
                    .set(Some(u64::from_le_bytes(n)));
            }
        }
        Ok(())
    }
}
