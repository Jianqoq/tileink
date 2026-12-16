//! The deformer uses a 768-wide RGBA32F texture. Its row pitch is exactly
//! 256 vertices of three float4s, already aligned for the GPU copy.
use super::*;
use crate::native::runtime::{
    ray::PoseInput,
    texture::{Allocation, Dx12Allocation},
};
pub(in crate::native::runtime::dx12) struct Pose {
    pub(in crate::native::runtime::dx12) vertices: ID3D12Resource,
    pub(in crate::native::runtime::dx12) bytes: u32,
    pub(super) previous: bool,
    image: Rc<Dx12Allocation>,
}
impl Pose {
    pub(super) fn new(
        device: &ID3D12Device,
        input: &PoseInput,
        old: Option<&Self>,
        refresh: bool,
    ) -> Result<Self> {
        let bytes = input.rows * 768 * 16;
        let vertices = match old {
            Some(p) => p.vertices.clone(),
            None => buffer::create(
                device,
                bytes as usize,
                D3D12_HEAP_TYPE_DEFAULT,
                D3D12_RESOURCE_STATE_COMMON,
                D3D12_RESOURCE_FLAG_NONE,
                None,
            )?,
        };
        let Allocation::Dx12(image) = &input.image.allocation;
        Ok(Self {
            image: std::rc::Rc::clone(image),
            bytes,
            vertices,
            previous: old.is_some() && refresh,
        })
    }
    pub(super) fn record(&self, list: &ID3D12GraphicsCommandList) {
        let prev = self.image.state.get();
        let image = &self.image.resource;
        buffer::transition(list, image, prev, D3D12_RESOURCE_STATE_COPY_SOURCE);
        buffer::transition(
            list,
            &self.vertices,
            D3D12_RESOURCE_STATE_COMMON,
            D3D12_RESOURCE_STATE_COPY_DEST,
        );
        let layout = D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
            Offset: 0,
            Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                Format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R32G32B32A32_FLOAT,
                Width: 768,
                Height: self.bytes / (768 * 16),
                Depth: 1,
                RowPitch: 768 * 16,
            },
        };
        // SAFETY: layout exactly matches Stream allocation and the target
        // size. Restore the persistent image's tracked state before drawing.
        unsafe {
            super::super::compute_texture::copy(list, image, &self.vertices, layout, 0, false);
        }
        buffer::transition(list, image, D3D12_RESOURCE_STATE_COPY_SOURCE, prev);
        buffer::transition(
            list,
            &self.vertices,
            D3D12_RESOURCE_STATE_COPY_DEST,
            D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
        );
    }
}
