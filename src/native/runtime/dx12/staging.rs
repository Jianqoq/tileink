//! Upload resources are recycled only after the owning submission's fence completes.
use super::{Result, buffer};
use windows::Win32::Graphics::Direct3D12::*;

// Completed device-local uploads are kept separate from the regular upload
// pool. Reusing a large setup buffer here could put random shader reads on
// the PCIe bus, or retire a still useful allocation on the next small pass.
#[derive(Clone)]
pub(super) struct Stream {
    pub resource: ID3D12Resource,
    capacity: usize,
}

#[derive(Clone, Default)]
pub(super) struct Streams {
    supported: std::cell::OnceCell<bool>,
    idle: Vec<Stream>,
}

impl Streams {
    pub fn retire(&mut self, stream: Stream) {
        self.idle.push(stream);
    }

    pub fn prepare(&mut self, device: &ID3D12Device, data: &[u8]) -> Option<Stream> {
        if !*self.supported.get_or_init(|| {
            let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS16::default();
            // SAFETY: the record type corresponds to the OPTIONS16 query.
            let found = unsafe {
                super::features::check(device, D3D12_FEATURE_D3D12_OPTIONS16, &mut options)
            };
            found && options.GPUUploadHeapSupported.as_bool()
        }) {
            return None;
        }
        let stream = match self.idle.pop() {
            Some(stream) if stream.capacity >= data.len() => stream,
            _ => {
                let capacity = super::buffer_cache::capacity(data.len())?;
                let resource = buffer::create(
                    device,
                    capacity,
                    D3D12_HEAP_TYPE_GPU_UPLOAD,
                    // The first SRV access promotes this buffer from COMMON.
                    D3D12_RESOURCE_STATE_COMMON,
                    D3D12_RESOURCE_FLAG_NONE,
                    None,
                )
                .ok()?;
                Stream { resource, capacity }
            }
        };
        // Allocation or mapping failure leaves the original CPU bytes intact.
        write_to(&stream.resource, data.len(), |dst| dst.write(0, data)).ok()?;
        Some(stream)
    }
}

pub(super) fn prepare(
    device: &ID3D12Device,
    contents: &[u8],
    cached: &mut super::buffer_cache::Available,
) -> Result<super::buffer_cache::Buffer> {
    prepare_with(device, contents.len(), cached, |mapped| {
        mapped.write(0, contents);
    })
}

/// Writes directly into retired upload storage, avoiding a second CPU packing buffer.
pub(super) fn prepare_with(
    device: &ID3D12Device,
    size: usize,
    cached: &mut super::buffer_cache::Available,
    write: impl FnOnce(&mut Mapped<'_>),
) -> Result<super::buffer_cache::Buffer> {
    let resource = match cached.take(size) {
        Some(resource) => resource,
        None => buffer::create(
            device,
            super::buffer_cache::capacity(size).ok_or("DX12 upload capacity overflow")?,
            D3D12_HEAP_TYPE_UPLOAD,
            D3D12_RESOURCE_STATE_GENERIC_READ,
            D3D12_RESOURCE_FLAG_NONE,
            None,
        )?
        .into(),
    };
    write_to(&resource.resource, size, write)?;
    Ok(resource)
}

fn write_to(
    resource: &ID3D12Resource,
    size: usize,
    write: impl FnOnce(&mut Mapped<'_>),
) -> Result<()> {
    // SAFETY: The acquired upload resource owns at least size bytes and remains retained until the paired Unmap.
    unsafe {
        let mut pointer = std::ptr::null_mut();
        resource.Map(
            0,
            Some(&D3D12_RANGE { Begin: 0, End: 0 }),
            Some(&raw mut pointer),
        )?;
        let mut mapped = Mapped {
            resource,
            pointer: pointer.cast(),
            size,
        };
        write(&mut mapped);
    }
    Ok(())
}

pub(super) struct Mapped<'a> {
    resource: &'a ID3D12Resource,
    pointer: *mut u8,
    size: usize,
}

impl Mapped<'_> {
    pub fn write(&mut self, offset: usize, bytes: &[u8]) {
        assert!(offset <= self.size && bytes.len() <= self.size - offset);
        // The mapping is exclusively owned until Drop. Padding need not be initialized:
        // texture copies consume only the texels described by each footprint.
        // SAFETY: The upload planner bounds offset plus byte length by the mapped allocation; source and destination do not overlap.
        unsafe {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), self.pointer.add(offset), bytes.len());
        }
    }
}

impl Drop for Mapped<'_> {
    fn drop(&mut self) {
        // SAFETY: This owner mapped the resource once; size bounds the written range and no later writes use the pointer.
        unsafe {
            self.resource.Unmap(
                0,
                Some(&D3D12_RANGE {
                    Begin: 0,
                    End: self.size,
                }),
            );
        }
    }
}
