//! Each row contains 256 vertices, aligned for either RGBA32F pose layout.
use super::*;
use crate::native::runtime::{
    ray::PoseInput,
    texture::{Allocation, Dx12Allocation},
};
pub(in crate::native::runtime::dx12) struct Pose {
    pub(in crate::native::runtime::dx12) vertices: ID3D12Resource,
    pub(in crate::native::runtime::dx12) bytes: u32,
    width: u32,
    pub(super) upload: bool,
    pub(super) previous: bool,
    pub(super) mask: Option<Rc<micromap::Mask>>,
    pub(super) bake: bool,
    image: Rc<Dx12Allocation>,
}
impl Pose {
    pub(super) fn allocate(device: &ID3D12Device, input: &PoseInput) -> Result<ID3D12Resource> {
        let [width, height] = input.size;
        buffer::create(
            device,
            (width * height * 16) as usize,
            D3D12_HEAP_TYPE_DEFAULT,
            D3D12_RESOURCE_STATE_COMMON,
            D3D12_RESOURCE_FLAG_NONE,
            None,
        )
    }
    pub(super) fn new(
        (vertices, upload): (ID3D12Resource, bool),
        input: &PoseInput,
        old: Option<&Self>,
        refresh: bool,
    ) -> Self {
        let [width, height] = input.size;
        let bytes = width * height * 16;
        let Allocation::Dx12(image) = &input.image.allocation;
        Self {
            upload,
            image: std::rc::Rc::clone(image),
            bytes,
            width,
            vertices,
            previous: old.is_some() && refresh,
            mask: old.and_then(|p| p.mask.clone()),
            bake: false,
        }
    }
    pub(super) fn record_batch<'a>(
        list: &ID3D12GraphicsCommandList,
        poses: impl Iterator<Item = &'a Self> + Clone,
    ) {
        // Build::pose_buffers assigns one uploader per shared stream within
        // each build phase. The copies have disjoint destinations, so the
        // only dependencies are on their producers and the following builds.
        let uploads = poses.filter(|pose| pose.upload);
        let mut begin = buffer::Barriers::default();
        let mut end = buffer::Barriers::default();
        for pose in uploads.clone() {
            let image = &pose.image.resource;
            let prev = pose.image.state.get();
            let mut source = prev;
            let mut target = D3D12_RESOURCE_STATE_COMMON;
            begin.require(image, &mut source, D3D12_RESOURCE_STATE_COPY_SOURCE);
            begin.require(&pose.vertices, &mut target, D3D12_RESOURCE_STATE_COPY_DEST);
            end.require(image, &mut source, prev);
            end.require(
                &pose.vertices,
                &mut target,
                D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
            );
        }
        begin.flush(list);
        for pose in uploads {
            pose.copy(list);
        }
        end.flush(list);
    }

    fn copy(&self, list: &ID3D12GraphicsCommandList) {
        let image = &self.image.resource;
        let layout = D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
            Offset: 0,
            Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                Format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R32G32B32A32_FLOAT,
                Width: self.width,
                Height: self.bytes / (self.width * 16),
                Depth: 1,
                RowPitch: self.width * 16,
            },
        };
        // SAFETY: layout exactly matches Stream allocation and the target
        // size. Both resources are in copy states for the whole batch.
        unsafe {
            super::super::compute_texture::copy(list, image, &self.vertices, layout, 0, false);
        }
    }
}
