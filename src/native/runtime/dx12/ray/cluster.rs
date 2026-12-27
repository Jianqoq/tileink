//! NVAPI V1 multi-indirect triangle clusters. Rebuild only changed meshes.
use super::{
    nvapi::{lookup, version},
    partition::address,
    *,
};
use crate::native::runtime::{
    buffer::Allocation,
    ray::cluster::{Limits, Operation, Plan, Source},
};
use std::{ffi::c_void, sync::OnceLock};
type Ptr = *mut c_void;
type Sizes = unsafe extern "C" fn(Ptr, *const Prebuild) -> i32;
type Execute = unsafe extern "C" fn(Ptr, *const Params) -> i32;
struct Api {
    sizes: Sizes,
    run: Execute,
}

const LIMITS: Limits = Limits {
    scratch_alignment: 256,
    cluster_alignment: 128,
    template_alignment: 32,
    bottom_alignment: 256,
    max_geometry: 0x00ff_ffff,
    max_vertices: 256,
    max_triangles: 256,
};
#[repr(C)]
struct Inputs {
    count: u32,
    flags: u32,
    kind: u32,
    mode: u32,
    data: [u32; 8],
}
#[repr(C)]
struct Prebuild {
    version: u32,
    inputs: *const Inputs,
    sizes: *mut [u64; 2],
}
#[repr(C)]
struct Desc {
    inputs: Inputs,
    resolution: u32,
    implicit: u64,
    scratch: u64,
    destinations: [u64; 2],
    sizes: [u64; 2],
    args: [u64; 2],
    count: u64,
}
#[repr(C)]
struct Params {
    version: u32,
    desc: *const Desc,
}
const _: () = assert!(size_of::<Inputs>() == 48 && size_of::<Desc>() == 128);

fn api() -> Option<&'static Api> {
    static API: OnceLock<Option<Api>> = OnceLock::new();
    API.get_or_init(|| {
        // SAFETY: The V1 entry IDs, record layout and calling convention
        // match nvapi_interface.h and nvapi.h (cluster operations).
        unsafe {
            Some(Api {
                sizes: std::mem::transmute::<Ptr, Sizes>(lookup(0x5c91_63f4)?),
                run: std::mem::transmute::<Ptr, Execute>(lookup(0x67c7_98af)?),
            })
        }
    })
    .as_ref()
}
impl Dx12 {
    pub(in crate::native::runtime) fn mega_geometry(&self) -> bool {
        self.ray_queries() && api().is_some() && nvapi::supports(self.gpu.device.as_raw(), 3)
    }
}
const fn inputs(op: Operation) -> Inputs {
    Inputs {
        count: op.count,
        // FAST_TRACE, plus ALLOW_OMM for every operation using a linked mask.
        flags: 1 | if op.omm { 8 } else { 0 },
        kind: op.kind,
        mode: 1, // explicit destinations
        data: op.data,
    }
}
pub(super) fn plan(
    device: &ID3D12Device5,
    data: &Build,
    prior: Option<&Storage>,
) -> Result<Option<Rc<Plan>>> {
    if !data.meshes.iter().any(|m| m.clustered) {
        return Ok(None);
    }
    if let Some(old) = prior
        .and_then(|s| s.clusters.as_ref())
        .filter(|o| o.plan.reusable(data))
    {
        return Ok(Some(Rc::clone(&old.plan)));
    }
    let api = api().ok_or("NVAPI cluster operations unavailable")?;
    Plan::new(
        data,
        LIMITS,
        DXGI_FORMAT_R32G32B32_FLOAT.0 as u32,
        true,
        |op| {
            let input = inputs(op);
            let mut sizes = [0u64; 2];
            let p = Prebuild {
                version: version::<Prebuild>(),
                inputs: &raw const input,
                sizes: &raw mut sizes,
            };
            // SAFETY: Both pointers refer to the synchronous V1 prebuild arguments.
            let code = unsafe { (api.sizes)(device.as_raw(), &raw const p) };
            if code != 0 {
                return Err(format!("NVAPI cluster prebuild {} failed ({code})", op.kind).into());
            }
            Ok(sizes)
        },
    )
}
pub(super) const fn reserved(plan: &Plan) -> u64 {
    plan.destinations.next_multiple_of(LIMITS.scratch_alignment)
}
pub(super) struct Ops {
    pub(super) plan: Rc<Plan>,
    packet: ID3D12Resource,
    vertices: std::cell::RefCell<Option<ID3D12Resource>>,
}
impl Ops {
    pub(super) fn new(
        device: &ID3D12Device,
        data: &Build,
        plan: Rc<Plan>,
        prior: Option<&Storage>,
        poses: &[Option<Pose>],
        masks: &[Option<super::MaskBinding>],
        bottom: &[Rc<Bottom>],
    ) -> Result<Rc<Self>> {
        if let Some(old) = prior
            .and_then(|s| s.clusters.as_ref())
            .filter(|o| Rc::ptr_eq(&o.plan, &plan))
        {
            return Ok(Rc::clone(old));
        }
        let vertices = (plan.vertex_bytes > 0)
            .then(|| {
                buffer::create(
                    device,
                    plan.vertex_bytes as usize,
                    D3D12_HEAP_TYPE_DEFAULT,
                    D3D12_RESOURCE_STATE_COMMON,
                    D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
                    None,
                )
            })
            .transpose()?;
        let packet = buffer::create(
            device,
            usize::try_from(plan.input_bytes)?,
            D3D12_HEAP_TYPE_UPLOAD,
            D3D12_RESOURCE_STATE_GENERIC_READ,
            D3D12_RESOURCE_FLAG_NONE,
            None,
        )?;
        let bytes = plan.encode(
            address(&packet),
            vertices.as_ref().map_or(0, address),
            LIMITS,
            data,
            |i| {
                let m = &data.meshes[i];
                let pose = poses[i].as_ref();
                let (base, indices) = m.geometry.addresses(pose.map(Pose::buffer), address);
                Source {
                    output: address(&bottom[i].handle),
                    vertices: bottom[i].animation.as_ref().map_or(base, |a| a.address),
                    indices,
                    stride: m.vertex_stride(),
                    opacity: masks[i].as_ref().map(|b| b.map.addresses()),
                }
            },
        )?;
        // SAFETY: Fresh upload heap, no submitted readers. The encoded bytes
        // include GPU addresses into this same allocation, hence map after create.
        unsafe {
            let mut dst = std::ptr::null_mut();
            packet.Map(0, Some(&D3D12_RANGE::default()), Some(&raw mut dst))?;
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), dst.cast(), bytes.len());
            packet.Unmap(0, None);
        }
        Ok(Rc::new(Self {
            plan,
            packet,
            vertices: std::cell::RefCell::new(vertices),
        }))
    }
    pub(super) fn start(&self, list: &ID3D12GraphicsCommandList, storage: &Storage) {
        let work = &storage.work.scratch;
        // The destination array is required to be a UAV even for explicit
        // input addresses. Keep it in the disjoint prefix of shared scratch.
        buffer::transition(
            list,
            work,
            D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
            D3D12_RESOURCE_STATE_COPY_DEST,
        );
        // SAFETY: plan sizes both buffers and the source never changes.
        unsafe { list.CopyBufferRegion(work, 0, &self.packet, 0, self.plan.destinations) };
        for slot in &self.plan.slots {
            if let Some(animation) = slot.animation
                && let Some(packed) = &storage.bottom[slot.index].animation
            {
                let Allocation::Dx12(src) = &packed.state.allocation;
                // The compact list and the CLAS address array referenced by
                // the BLAS differ. Keep the latter in the immutable packet.
                // SAFETY: the per-slot range is sized for every cluster.
                unsafe {
                    list.CopyBufferRegion(
                        work,
                        slot.clas.dest,
                        src,
                        u64::from(animation.destinations),
                        8 * u64::from(slot.clas.count),
                    );
                }
            }
        }
        buffer::transition(
            list,
            work,
            D3D12_RESOURCE_STATE_COPY_DEST,
            D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
        );
    }
    pub(super) fn record(
        &self,
        list: &ID3D12GraphicsCommandList4,
        storage: &Storage,
    ) -> Result<()> {
        let api = api().ok_or("NVAPI cluster command unavailable")?;
        let work = &storage.work.scratch;
        let va = address(work);
        let scratch = va + reserved(&self.plan);
        for slot in &self.plan.slots {
            let target = &storage.bottom[slot.index].handle;
            for op in slot.operations() {
                let [_, args, count] = slot.command(
                    address(&self.packet),
                    op,
                    storage.bottom[slot.index].animation.as_deref(),
                );
                let desc = Desc {
                    inputs: inputs(op),
                    resolution: 0,
                    implicit: 0,
                    scratch,
                    destinations: [va + op.dest, 8],
                    sizes: [0; 2],
                    args: [args, op.stride],
                    count,
                };
                let params = Params {
                    version: version::<Params>(),
                    desc: &raw const desc,
                };
                // SAFETY: The command list is live. Storage retains the argument
                // packet, source streams, CLAS, BLAS and scratch through retirement.
                let code = unsafe { (api.run)(list.as_raw(), &raw const params) };
                if code != 0 {
                    return Err(format!("NVAPI cluster build {} failed ({code})", op.kind).into());
                }
                buffer::uav_barrier(list, target);
                buffer::uav_barrier(list, work);
            }
        }
        Ok(())
    }
}
impl Storage {
    // On DX12 the normal pose copy is a texture-to-buffer transfer. With
    // clusters, the gather dispatch needs that buffer before the BLAS build.
    pub(in crate::native::runtime::dx12) fn stage_cluster_poses(
        &self,
        list: &ID3D12GraphicsCommandList,
    ) {
        if let Some(ops) = &self.clusters {
            let poses = ops
                .plan
                .slots
                .iter()
                .filter_map(|slot| self.poses[slot.index].as_ref());
            Pose::record_batch(list, poses);
        }
    }
    pub(in crate::native) fn cluster_positions(&self) -> Option<(&Plan, Option<Allocation>)> {
        let ops = self.clusters.as_ref()?;
        Some((
            &ops.plan,
            ops.vertices.borrow().clone().map(Allocation::Dx12),
        ))
    }
    pub(super) fn release_cluster_positions(&self) {
        // Only immutable indexed builds use this temporary gather. Pose
        // history and the direct-build descriptors live on the bottom
        // structure. The calling submission's fence has retired.
        if let Some(ops) = &self.clusters {
            ops.vertices.borrow_mut().take();
        }
    }
    pub(super) fn cluster_work(&self) -> u64 {
        self.clusters.as_ref().map_or(0, |o| {
            o.plan.input_bytes
                + if o.vertices.borrow().is_some() {
                    u64::from(o.plan.vertex_bytes)
                } else {
                    0
                }
        }) + self
            .bottom
            .iter()
            .filter_map(|b| b.animation.as_ref())
            .map(|a| u64::from(a.state.size))
            .sum::<u64>()
    }
}
