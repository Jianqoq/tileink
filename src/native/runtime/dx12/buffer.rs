use super::Result;
use std::mem::ManuallyDrop;
use windows::Win32::Graphics::{Direct3D12::*, Dxgi::Common::*};
pub(super) fn description(size: u64, flags: D3D12_RESOURCE_FLAGS) -> D3D12_RESOURCE_DESC {
    D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: size,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: flags,
        ..Default::default()
    }
}
pub fn create(
    device: &ID3D12Device,
    size: usize,
    heap: D3D12_HEAP_TYPE,
    state: D3D12_RESOURCE_STATES,
    flags: D3D12_RESOURCE_FLAGS,
    contents: Option<&[u8]>,
) -> Result<ID3D12Resource> {
    // SAFETY: The buffer descriptor uses the checked allocation size and a live device; the output COM resource is retained by its owner.
    unsafe {
        let desc = description(size as u64, flags);
        let properties = D3D12_HEAP_PROPERTIES {
            Type: heap,
            CreationNodeMask: 1,
            VisibleNodeMask: 1,
            ..Default::default()
        };
        let mut resource = None;
        device.CreateCommittedResource(
            &raw const properties,
            D3D12_HEAP_FLAG_NONE,
            &raw const desc,
            state,
            None,
            &raw mut resource,
        )?;
        let resource: ID3D12Resource =
            resource.ok_or("DX12 buffer creation returned no resource")?;
        use crate::native::runtime::allocations::{self, AllocationKind as Kind};
        let kind = if matches!(heap, D3D12_HEAP_TYPE_UPLOAD | D3D12_HEAP_TYPE_GPU_UPLOAD) {
            Kind::Upload
        } else if heap == D3D12_HEAP_TYPE_READBACK {
            Kind::Readback
        } else if state == D3D12_RESOURCE_STATE_RAYTRACING_ACCELERATION_STRUCTURE {
            Kind::Acceleration
        } else {
            Kind::Buffer
        };
        allocations::dx(device, &resource, &desc, heap, kind);
        if let Some(contents) = contents {
            let mut pointer = std::ptr::null_mut();
            resource.Map(
                0,
                Some(&D3D12_RANGE { Begin: 0, End: 0 }),
                Some(&raw mut pointer),
            )?;
            std::ptr::copy_nonoverlapping(contents.as_ptr(), pointer.cast(), contents.len());
            resource.Unmap(0, None);
        }
        Ok(resource)
    }
}
pub fn transition(
    list: &ID3D12GraphicsCommandList,
    resource: &ID3D12Resource,
    before: D3D12_RESOURCE_STATES,
    after: D3D12_RESOURCE_STATES,
) {
    let mut barrier = make_transition(resource, before, after);
    record(list, std::slice::from_mut(&mut barrier));
}
pub fn read(readback: &ID3D12Resource, size: usize) -> Result<Vec<u8>> {
    // SAFETY: Completion precedes readback; the retained buffer contains size readable bytes and is unmapped after copying.
    unsafe {
        let mut pointer = std::ptr::null_mut();
        readback.Map(
            0,
            Some(&D3D12_RANGE {
                Begin: 0,
                End: size,
            }),
            Some(&raw mut pointer),
        )?;
        let bytes = std::slice::from_raw_parts(pointer.cast::<u8>(), size).to_vec();
        readback.Unmap(0, Some(&D3D12_RANGE { Begin: 0, End: 0 }));
        Ok(bytes)
    }
}
pub fn uav_barrier(list: &ID3D12GraphicsCommandList, resource: &ID3D12Resource) {
    let mut barrier = make_uav(resource);
    record(list, std::slice::from_mut(&mut barrier));
}

fn make_transition(
    resource: &ID3D12Resource,
    before: D3D12_RESOURCE_STATES,
    after: D3D12_RESOURCE_STATES,
) -> D3D12_RESOURCE_BARRIER {
    D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            Transition: ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                pResource: ManuallyDrop::new(Some(resource.clone())),
                Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                StateBefore: before,
                StateAfter: after,
            }),
        },
        ..Default::default()
    }
}

fn make_uav(resource: &ID3D12Resource) -> D3D12_RESOURCE_BARRIER {
    D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_UAV,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            UAV: ManuallyDrop::new(D3D12_RESOURCE_UAV_BARRIER {
                pResource: ManuallyDrop::new(Some(resource.clone())),
            }),
        },
        ..Default::default()
    }
}

fn record(list: &ID3D12GraphicsCommandList, barriers: &mut [D3D12_RESOURCE_BARRIER]) {
    // SAFETY: Only the two constructors above create barriers. Each retains
    // one live COM resource for recording. Release that union member once.
    unsafe {
        list.ResourceBarrier(barriers);
    }
    release(barriers);
}

fn release(barriers: &mut [D3D12_RESOURCE_BARRIER]) {
    for barrier in barriers {
        // SAFETY: The tag selects the initialized union field. The owner
        // clears recorded entries and only drops unsubmitted ones on unwind.
        unsafe {
            if barrier.Type == D3D12_RESOURCE_BARRIER_TYPE_TRANSITION {
                ManuallyDrop::drop(&mut (*barrier.Anonymous.Transition).pResource);
            } else {
                ManuallyDrop::drop(&mut (*barrier.Anonymous.UAV).pResource);
            }
        }
    }
}

fn dependency(
    before: D3D12_RESOURCE_STATES,
    after: D3D12_RESOURCE_STATES,
) -> Option<D3D12_RESOURCE_BARRIER_TYPE> {
    if before != after {
        Some(D3D12_RESOURCE_BARRIER_TYPE_TRANSITION)
    } else if after == D3D12_RESOURCE_STATE_UNORDERED_ACCESS {
        Some(D3D12_RESOURCE_BARRIER_TYPE_UAV)
    } else {
        None
    }
}

/// All transitions at one dispatch boundary can be issued together. Keep UAV
/// ordering per resource so unrelated writes can still run independently.
#[derive(Default)]
pub(super) struct Barriers(Vec<D3D12_RESOURCE_BARRIER>);
impl Barriers {
    pub(super) const fn len(&self) -> usize {
        self.0.len()
    }
    pub(super) fn require(
        &mut self,
        resource: &ID3D12Resource,
        before: &mut D3D12_RESOURCE_STATES,
        after: D3D12_RESOURCE_STATES,
    ) {
        if let Some(kind) = dependency(*before, after) {
            self.0
                .push(if kind == D3D12_RESOURCE_BARRIER_TYPE_TRANSITION {
                    make_transition(resource, *before, after)
                } else {
                    make_uav(resource)
                });
            *before = after;
        }
    }
    pub(super) fn order_uav(&mut self, resource: &ID3D12Resource) {
        self.0.push(make_uav(resource));
    }
    pub(super) fn flush(&mut self, list: &ID3D12GraphicsCommandList) {
        if !self.0.is_empty() {
            record(list, &mut self.0);
            self.0.clear();
        }
    }
}

impl Drop for Barriers {
    fn drop(&mut self) {
        release(&mut self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unchanged_uav_still_orders_writes_but_shared_reads_do_not() {
        let read = D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;
        let write = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
        assert_eq!(dependency(read, read), None);
        assert_eq!(
            dependency(write, write),
            Some(D3D12_RESOURCE_BARRIER_TYPE_UAV)
        );
        for (from, to) in [(read, write), (write, read)] {
            assert_eq!(
                dependency(from, to),
                Some(D3D12_RESOURCE_BARRIER_TYPE_TRANSITION)
            );
        }
    }
}
