use crate::native::runtime::compute::TextureCopy;
use std::mem::ManuallyDrop;
use windows::Win32::Graphics::Direct3D12::*;

/// Caller owns the resource leases and transitioned both textures to copy states.
pub(super) unsafe fn record(
    list: &ID3D12GraphicsCommandList,
    source: &ID3D12Resource,
    destination: &ID3D12Resource,
    copy: &TextureCopy,
) {
    // SAFETY: The recorded copy was validated with these exact subresources.
    unsafe {
        region(
            list,
            source,
            destination,
            copy.source_origin,
            copy.destination_origin,
            copy.extent,
        );
    }
}

/// Both resources must be retained, in copy states, and the box in bounds.
pub(super) unsafe fn region(
    list: &ID3D12GraphicsCommandList,
    source: &ID3D12Resource,
    destination: &ID3D12Resource,
    src_origin: [u32; 3],
    dst_origin: [u32; 3],
    extent: [u32; 3],
) {
    // SAFETY: Batch validation bounds subresources and copy extents; both resources and the command list are retained on the same device.
    unsafe {
        for layer in 0..extent[2] {
            let mut src = D3D12_TEXTURE_COPY_LOCATION {
                pResource: ManuallyDrop::new(Some(source.clone())),
                Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                    SubresourceIndex: src_origin[2] + layer,
                },
            };
            let mut dst = D3D12_TEXTURE_COPY_LOCATION {
                pResource: ManuallyDrop::new(Some(destination.clone())),
                Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                    SubresourceIndex: dst_origin[2] + layer,
                },
            };
            let region = D3D12_BOX {
                left: src_origin[0],
                top: src_origin[1],
                front: 0,
                right: src_origin[0] + extent[0],
                bottom: src_origin[1] + extent[1],
                back: 1,
            };
            list.CopyTextureRegion(
                &raw const dst,
                dst_origin[0],
                dst_origin[1],
                0,
                &raw const src,
                Some(&raw const region),
            );
            ManuallyDrop::drop(&mut src.pResource);
            ManuallyDrop::drop(&mut dst.pResource);
        }
    }
}
