//! Each row contains 256 vertices, aligned for either RGBA32F pose layout.
use super::*;
use crate::native::runtime::{
    buffer::{Allocation as Vertices, State},
    ray::{PoseBuffer, PoseInput},
    texture::{Allocation, Dx12Allocation},
};
pub(in crate::native::runtime::dx12) struct Pose {
    pub(in crate::native::runtime::dx12) vertices: Rc<State>,
    pub(in crate::native::runtime::dx12) bytes: u32,
    width: u32,
    pub(super) previous: bool,
    pub(super) mask: Option<Rc<micromap::Mask>>,
    pub(super) bake: bool,
    upload: Option<Rc<Dx12Allocation>>,
}
impl Pose {
    pub(in crate::native::runtime::dx12) fn buffer(&self) -> &ID3D12Resource {
        let Vertices::Dx12(buffer) = &self.vertices.allocation;
        buffer
    }
    pub(super) fn allocate(device: &ID3D12Device, input: &PoseInput) -> Result<Vertices> {
        let [width, height] = input.size;
        buffer::create(
            device,
            (width * height * 16) as usize,
            D3D12_HEAP_TYPE_DEFAULT,
            D3D12_RESOURCE_STATE_COMMON,
            D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
            None,
        )
        .map(Vertices::Dx12)
    }
    pub(super) fn new(
        PoseBuffer { vertices, upload }: PoseBuffer,
        input: &PoseInput,
        old: Option<&Self>,
        refresh: bool,
    ) -> Result<Self> {
        let [width, height] = input.size;
        let bytes = width * height * 16;
        let upload = if upload {
            let image = input.source.atlas().ok_or("missing pose transfer source")?;
            let Allocation::Dx12(texture) = &image.allocation;
            Some(Rc::clone(texture))
        } else {
            None
        };
        Ok(Self {
            upload,
            bytes,
            width,
            vertices,
            previous: old.is_some() && refresh,
            mask: old.and_then(|p| p.mask.clone()),
            bake: false,
        })
    }
    pub(super) fn record_batch<'a>(
        list: &ID3D12GraphicsCommandList,
        poses: impl Iterator<Item = &'a Self> + Clone,
    ) {
        // Build::pose_buffers assigns one uploader per shared stream.
        // The copies have disjoint destinations, so the
        // only dependencies are on their producers and the following builds.
        let uploads = poses.filter_map(|pose| Some((pose, pose.upload.as_deref()?)));
        let mut begin = buffer::Barriers::default();
        let mut end = buffer::Barriers::default();
        for (pose, atlas) in uploads.clone() {
            let image = &atlas.resource;
            let prev = atlas.state.get();
            let mut source = prev;
            let mut target = D3D12_RESOURCE_STATE_COMMON;
            begin.require(image, &mut source, D3D12_RESOURCE_STATE_COPY_SOURCE);
            begin.require(pose.buffer(), &mut target, D3D12_RESOURCE_STATE_COPY_DEST);
            end.require(image, &mut source, prev);
            end.require(
                pose.buffer(),
                &mut target,
                D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
            );
        }
        begin.flush(list);
        for (pose, atlas) in uploads {
            pose.copy(list, &atlas.resource);
        }
        end.flush(list);
    }

    fn copy(&self, list: &ID3D12GraphicsCommandList, image: &ID3D12Resource) {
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
            super::super::compute_texture::copy(list, image, self.buffer(), layout, 0, false);
        }
    }
}
