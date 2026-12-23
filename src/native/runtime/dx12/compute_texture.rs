use super::{
    super::{Result, compute::Texture},
    buffer,
};
use std::mem::ManuallyDrop;
use windows::Win32::Graphics::{Direct3D12::*, Dxgi::Common::*};

#[derive(Clone)]
pub(super) struct Readback {
    pub(super) resource: ID3D12Resource,
    size: usize,
    layout: Option<TextureLayout>,
}
#[derive(Clone)]
pub(super) struct TextureLayout {
    footprints: Vec<D3D12_PLACED_SUBRESOURCE_FOOTPRINT>,
    size: usize,
    rows: usize,
    row_bytes: usize,
}
impl TextureLayout {
    pub(super) fn new(device: &ID3D12Device, desc: &D3D12_RESOURCE_DESC) -> Result<Self> {
        let mut footprints =
            vec![D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default(); desc.DepthOrArraySize as usize];
        let mut total = 0;
        // Ask the device for block rows and unpadded row bytes as well as
        // pitch. These differ from pixel rows for compressed assets.
        let mut rows = vec![0; footprints.len()];
        let mut row_bytes = vec![0; footprints.len()];
        // SAFETY: The descriptor is live and the output arrays contain one slot per requested subresource.
        unsafe {
            device.GetCopyableFootprints(
                desc,
                0,
                footprints.len() as u32,
                0,
                Some(footprints.as_mut_ptr()),
                Some(rows.as_mut_ptr()),
                Some(row_bytes.as_mut_ptr()),
                Some(&raw mut total),
            );
        }
        if total == u64::MAX {
            return Err("invalid native DX12 texture footprints".into());
        }
        Ok(Self {
            footprints,
            size: usize::try_from(total)?,
            rows: rows[0] as usize,
            row_bytes: usize::try_from(row_bytes[0])?,
        })
    }
    fn rows(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
        // Array subresources have independent device footprints, including layer gaps.
        self.footprints
            .iter()
            .enumerate()
            .flat_map(move |(layer, footprint)| {
                (0..self.rows).map(move |row| {
                    (
                        footprint.Offset as usize + row * footprint.Footprint.RowPitch as usize,
                        (layer * self.rows + row) * self.row_bytes,
                    )
                })
            })
    }
}
impl Readback {
    pub const fn buffer(resource: ID3D12Resource, size: usize) -> Self {
        Self {
            resource,
            size,
            layout: None,
        }
    }
    pub fn read(&self) -> Result<Vec<u8>> {
        let bytes = buffer::read(&self.resource, self.size)?;
        let Some(layout) = &self.layout else {
            return Ok(bytes);
        };
        if let [layer] = layout.footprints.as_slice()
            && layer.Offset == 0
            && layer.Footprint.RowPitch as usize == layout.row_bytes
            && layout.rows * layout.row_bytes == bytes.len()
        {
            return Ok(bytes);
        }
        let mut packed = vec![0; layout.footprints.len() * layout.rows * layout.row_bytes];
        for (source, destination) in layout.rows() {
            packed[destination..destination + layout.row_bytes]
                .copy_from_slice(&bytes[source..source + layout.row_bytes]);
        }
        Ok(packed)
    }
}
pub(super) unsafe fn copy(
    list: &ID3D12GraphicsCommandList,
    texture: &ID3D12Resource,
    transfer: &ID3D12Resource,
    layout: D3D12_PLACED_SUBRESOURCE_FOOTPRINT,
    layer: u32,
    upload: bool,
) {
    // SAFETY: The computed footprints bound buffer offsets and row pitches; source and destination are retained same-device resources.
    unsafe {
        let mut image = D3D12_TEXTURE_COPY_LOCATION {
            pResource: ManuallyDrop::new(Some(texture.clone())),
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                SubresourceIndex: layer,
            },
        };
        let mut buffer = D3D12_TEXTURE_COPY_LOCATION {
            pResource: ManuallyDrop::new(Some(transfer.clone())),
            Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                PlacedFootprint: layout,
            },
        };
        let (destination, source) = if upload {
            (&image, &buffer)
        } else {
            (&buffer, &image)
        };
        list.CopyTextureRegion(destination, 0, 0, 0, source, None);
        ManuallyDrop::drop(&mut image.pResource);
        ManuallyDrop::drop(&mut buffer.pResource);
    }
}

pub(super) fn upload(
    device: &ID3D12Device,
    list: &ID3D12GraphicsCommandList,
    input: &Texture,
    cached: &mut super::buffer_cache::Available,
    pool: &mut super::texture_cache::Pool,
    textures: &mut Vec<super::texture_cache::Image>,
) -> Result<(ID3D12Resource, super::buffer_cache::Buffer)> {
    // SAFETY: Validated texture extents and upload layout bound every copy; frame ownership retains resources until completion.
    unsafe {
        let mut lease = None;
        let persistent_layout;
        let (texture, layout) = if let Some(texture) = &input.persistent {
            let crate::native::runtime::texture::Allocation::Dx12(allocation) =
                &texture.state.allocation;
            buffer::transition(
                list,
                &allocation.resource,
                allocation.state.get(),
                D3D12_RESOURCE_STATE_COPY_DEST,
            );
            persistent_layout = TextureLayout::new(device, &allocation.resource.GetDesc())?;
            (allocation.resource.clone(), &persistent_layout)
        } else {
            let image = lease.insert(pool.acquire(device, input)?);
            (image.resource.clone(), &image.layout)
        };
        let upload = super::staging::prepare_with(device, layout.size, cached, |mapped| {
            for (destination, source) in layout.rows() {
                mapped.write(destination, &input.bytes[source..source + layout.row_bytes]);
            }
        })?;
        for (layer, footprint) in layout.footprints.iter().enumerate() {
            copy(
                list,
                &texture,
                &upload.resource,
                *footprint,
                layer as u32,
                true,
            );
        }
        if let Some(image) = lease {
            textures.push(image);
        }
        Ok((texture, upload))
    }
}

pub(super) fn readback(
    device: &ID3D12Device,
    list: &ID3D12GraphicsCommandList,
    texture: &ID3D12Resource,
    pool: &mut super::buffer_cache::Readbacks,
) -> Result<Readback> {
    // SAFETY: The retained texture descriptor determines a bounded readback allocation and matching copy footprints.
    unsafe {
        let desc = texture.GetDesc();
        let layout = TextureLayout::new(device, &desc)?;
        let size = layout.size;
        let resource = pool.acquire(device, size)?;
        for (layer, footprint) in layout.footprints.iter().enumerate() {
            copy(list, texture, &resource, *footprint, layer as u32, false);
        }
        Ok(Readback {
            resource,
            size,
            layout: Some(layout),
        })
    }
}

pub(super) const fn block_format(f: crate::scene3d::pbr::BlockFormat) -> Option<DXGI_FORMAT> {
    use crate::scene3d::pbr::BlockFormat as F;
    match f {
        F::Bc1Rgb | F::Bc1Rgba => Some(DXGI_FORMAT_BC1_UNORM),
        F::Bc2 => Some(DXGI_FORMAT_BC2_UNORM),
        F::Bc3 => Some(DXGI_FORMAT_BC3_UNORM),
        F::Bc4 => Some(DXGI_FORMAT_BC4_UNORM),
        F::Bc4Signed => Some(DXGI_FORMAT_BC4_SNORM),
        F::Bc5 => Some(DXGI_FORMAT_BC5_UNORM),
        F::Bc5Signed => Some(DXGI_FORMAT_BC5_SNORM),
        F::Bc6h => Some(DXGI_FORMAT_BC6H_UF16),
        F::Bc6hSigned => Some(DXGI_FORMAT_BC6H_SF16),
        F::Bc7 => Some(DXGI_FORMAT_BC7_UNORM),
        _ => None,
    }
}

pub(super) fn allocate(
    device: &ID3D12Device,
    size: [u32; 2],
    layers: u32,
    format: crate::ShaderTextureFormat,
    blocks: Option<crate::scene3d::pbr::BlockFormat>,
    state: D3D12_RESOURCE_STATES,
) -> Result<ID3D12Resource> {
    // SAFETY: Checked dimensions and layer count form the descriptor; the live device writes an owned resource output.
    unsafe {
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: u64::from(size[0]),
            Height: size[1],
            DepthOrArraySize: u16::try_from(layers)?,
            MipLevels: 1,
            Format: if let Some(f) = blocks {
                block_format(f).ok_or("unsupported DX12 compressed format")?
            } else {
                match format {
                    crate::ShaderTextureFormat::Rgba8Unorm => DXGI_FORMAT_R8G8B8A8_UNORM,
                    crate::ShaderTextureFormat::R32Float => DXGI_FORMAT_R32_FLOAT,
                    crate::ShaderTextureFormat::Rg16Float => DXGI_FORMAT_R16G16_FLOAT,
                    crate::ShaderTextureFormat::Rgb10a2Unorm => DXGI_FORMAT_R10G10B10A2_UNORM,
                    crate::ShaderTextureFormat::Rgba16Float => DXGI_FORMAT_R16G16B16A16_FLOAT,
                    crate::ShaderTextureFormat::Rgba32Float => DXGI_FORMAT_R32G32B32A32_FLOAT,
                }
            },
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Flags: if blocks.is_some() {
                D3D12_RESOURCE_FLAG_NONE
            } else if matches!(format, crate::ShaderTextureFormat::Rgba32Float) {
                // Let the driver choose a render-target-capable layout for wide
                // compute planes. UAV-only RGBA32F nearly doubled the cost of
                // sparse visibility/material writes on RTX. Still bound as UAV/SRV.
                D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS | D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET
            } else {
                D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS
            },
            ..Default::default()
        };
        let mut resource = None;
        device.CreateCommittedResource(
            &D3D12_HEAP_PROPERTIES {
                Type: D3D12_HEAP_TYPE_DEFAULT,
                CreationNodeMask: 1,
                VisibleNodeMask: 1,
                ..Default::default()
            },
            D3D12_HEAP_FLAG_NONE,
            &raw const desc,
            state,
            None,
            &raw mut resource,
        )?;
        use crate::native::runtime::allocations::{self, AllocationKind as Kind};
        let resource = resource.ok_or("DX12 Texture creation returned no resource")?;
        allocations::dx(
            device,
            &resource,
            &desc,
            D3D12_HEAP_TYPE_DEFAULT,
            Kind::Texture,
        );
        Ok(resource)
    }
}
