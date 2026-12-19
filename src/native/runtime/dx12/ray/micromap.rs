//! DXR 1.2 additions to d3d12.h not yet exposed by windows 0.62.
//! Keep the two pointer-bearing descriptors on the stack for the duration
//! of each synchronous prebuild / command recording call.
use super::{Geometry, Inputs, Rc, Result, buffer, partition::address};
use crate::native::runtime::ray::opacity::{Cutout, LEVEL, MAP_BYTES};
use windows::Win32::Graphics::{
    Direct3D12::*,
    Dxgi::Common::{DXGI_FORMAT, DXGI_FORMAT_R16_UINT},
};

const OC1_4_STATE: u32 = 2;
type Stream = D3D12_GPU_VIRTUAL_ADDRESS_AND_STRIDE;

#[repr(C)]
struct ArrayDesc {
    entries: u32,
    histogram: *const [u32; 3],
    data: u64,
    descriptors: Stream,
}
#[repr(C)]
struct Linkage {
    indices: Stream,
    format: DXGI_FORMAT,
    base: u32,
    array: u64,
}
#[repr(C)]
struct LinkedTriangles {
    triangles: *const D3D12_RAYTRACING_GEOMETRY_TRIANGLES_DESC,
    linkage: *const Linkage,
}
pub(super) struct Mask {
    input: ID3D12Resource,
    pub(super) array: ID3D12Resource,
    count: u32,
    pub(super) bytes: u64,
}
fn array_inputs<T>(input: &ID3D12Resource, count: u32, use_inputs: impl FnOnce(Inputs) -> T) -> T {
    let histogram = [count, LEVEL, OC1_4_STATE];
    let data = address(input);
    let desc = ArrayDesc {
        entries: 1,
        histogram: &raw const histogram,
        data,
        descriptors: Stream {
            StartAddress: data + u64::from(count) * MAP_BYTES as u64,
            StrideInBytes: 8,
        },
    };
    use_inputs(Inputs {
        Type: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE(2), // OPACITY_MICROMAP_ARRAY
        NumDescs: 1,
        DescsLayout: D3D12_ELEMENTS_LAYOUT_ARRAY,
        Anonymous: D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS_0 {
            pGeometryDescs: (&raw const desc).cast(), // pOpacityMicromapArrayDesc
        },
        ..Default::default()
    })
}
impl Mask {
    pub(super) fn addresses(&self) -> [u64; 2] {
        [
            address(&self.array),
            address(&self.input) + u64::from(self.count) * (MAP_BYTES as u64 + 8),
        ]
    }
    pub(super) fn new(
        device: &ID3D12Device,
        cutout: &Cutout,
        triangles: u32,
        order: Option<&[u8]>,
        prebuild: impl FnOnce(&Inputs) -> [u64; 2],
        scratch: &mut u64,
    ) -> Result<Rc<Self>> {
        let (mut raw, indices) = cutout.bake_ordered(triangles, order);
        let count = (raw.len() / MAP_BYTES) as u32;
        for i in 0..count {
            raw.extend_from_slice(bytemuck::bytes_of(&[
                i * MAP_BYTES as u32,
                LEVEL | (OC1_4_STATE << 16),
            ]));
        }
        raw.extend_from_slice(bytemuck::cast_slice(&indices));
        let input = buffer::create(
            device,
            raw.len(),
            D3D12_HEAP_TYPE_UPLOAD,
            D3D12_RESOURCE_STATE_GENERIC_READ,
            D3D12_RESOURCE_FLAG_NONE,
            Some(&raw),
        )?;
        let [size, work] = array_inputs(&input, count, |inputs| prebuild(&inputs));
        if size == 0 {
            return Err("DXR returned an empty opacity micromap array size".into());
        }
        *scratch = (*scratch).max(work);
        let array = buffer::create(
            device,
            size.try_into()?,
            D3D12_HEAP_TYPE_DEFAULT,
            D3D12_RESOURCE_STATE_RAYTRACING_ACCELERATION_STRUCTURE,
            D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
            None,
        )?;
        Ok(Rc::new(Self {
            input,
            array,
            count,
            bytes: size + raw.len() as u64,
        }))
    }
    pub(super) fn record(
        &self,
        build: impl FnOnce(Inputs, &ID3D12Resource, Option<&ID3D12Resource>),
    ) {
        array_inputs(&self.input, self.count, |inputs| {
            build(inputs, &self.array, None);
        });
    }
}
pub(super) fn with_geometry<T>(
    g: &Geometry,
    mask: Option<&Mask>,
    use_geometry: impl FnOnce(&Geometry) -> T,
) -> T {
    let Some(m) = mask else {
        return use_geometry(g);
    };
    let linkage = Linkage {
        indices: Stream {
            StartAddress: m.addresses()[1],
            StrideInBytes: 2,
        },
        format: DXGI_FORMAT_R16_UINT,
        base: 0,
        array: address(&m.array),
    };
    let mut linked = Geometry {
        Type: D3D12_RAYTRACING_GEOMETRY_TYPE(2), // OMM_TRIANGLES
        Flags: g.Flags,
        ..Default::default()
    };
    type Payload = D3D12_RAYTRACING_GEOMETRY_DESC_0;
    const {
        assert!(
            size_of::<LinkedTriangles>() <= size_of::<Payload>()
                && align_of::<LinkedTriangles>() <= align_of::<Payload>()
        );
    }
    // SAFETY: g always holds a TRIANGLES descriptor. The DXR 1.2 union
    // member fits the existing payload, and both pointees outlive this call.
    unsafe {
        (&raw mut linked.Anonymous)
            .cast::<LinkedTriangles>()
            .write(LinkedTriangles {
                triangles: &raw const g.Anonymous.Triangles,
                linkage: &raw const linkage,
            });
    }
    use_geometry(&linked)
}
