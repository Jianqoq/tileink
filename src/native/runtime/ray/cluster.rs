//! Native triangle CLAS and cluster BLAS share the same argument ABI on
//! NVAPI and Vulkan. The sum of geometry and primitive indices identifies
//! the original triangle, including for user-supplied noncontiguous groups.
mod partition;
use super::{Build, MeshInput, Rc};
use crate::native::runtime::{Result, graphics::PrimitiveId};
pub(in crate::native) use partition::Partition;

// Contiguous layouts can share one u8 identity index array, even for
// triangle soup. Prepared partitions carry their own compact local indices.
pub(in crate::native) const TRIANGLES: u32 = 64;
pub(in crate::native) const VERTICES: u32 = TRIANGLES * 3;
const INDEX_BYTES: u64 = VERTICES as u64;
const TRIANGLE_BYTES: u64 = 64;
const BOTTOM_BYTES: u64 = 16;

impl MeshInput {
    pub(in crate::native) fn cluster_count(&self) -> u32 {
        self.ray_partition.as_ref().map_or_else(
            || (self.indices / 3).div_ceil(self.cluster_width),
            |p| p.groups.len() as u32,
        )
    }
    pub(in crate::native) fn cluster_uv_order(&self) -> Option<&[u8]> {
        self.ray_partition
            .as_ref()
            .filter(|_| self.clustered)
            .map(|p| p.uv_order.as_slice())
    }
    const fn rebuild_clusters(&self) -> bool {
        self.cached.is_none() && (self.previous.is_none() || self.refresh)
    }
}

#[derive(Clone, Copy, Debug)]
pub(in crate::native) struct Limits {
    pub scratch_alignment: u64,
    pub cluster_alignment: u64,
    pub bottom_alignment: u64,
    pub max_geometry: u32,
    pub max_vertices: u32,
    pub max_triangles: u32,
}
#[derive(Clone, Copy)]
pub(in crate::native) struct Operation {
    pub count: u32,
    pub kind: u32,
    pub omm: bool,
    pub data: [u32; 8],
    pub dest: u64,
    pub args: u64,
    pub stride: u64,
}

#[derive(Clone, Copy)]
pub(in crate::native) struct Slot {
    pub index: usize,
    pub triangles: u32,
    pub position_offset: Option<u32>,
    pub bytes: u64,
    offset: u64,
    stride: u64,
    pub clas: Operation,
    pub blas: Operation,
}
/// A contiguous triangle soup references the raster or deformation buffer
/// directly. Indexed and spatial groups gather only their positions.
pub(in crate::native) struct Plan {
    pub slots: Vec<Slot>,
    pub vertex_bytes: u32,
    pub scratch: u64,
    pub destinations: u64,
    pub input_bytes: u64,
}

#[derive(Clone, Copy)]
pub(in crate::native) struct Source {
    pub output: u64,
    pub vertices: u64,
    pub indices: u64,
    pub stride: u32,
    pub opacity: Option<[u64; 2]>,
}

fn aligned(size: u64, alignment: u64) -> Result<u64> {
    size.checked_next_multiple_of(alignment)
        .ok_or_else(|| "invalid RTX Mega Geometry allocation size".into())
}
impl Plan {
    // Repeated pose updates have identical descriptors and addresses. A
    // different slot, topology, pose allocation or micromap forbids reuse.
    pub fn reusable(&self, data: &Build) -> bool {
        let mut slots = self.slots.iter();
        for (i, m) in data
            .meshes
            .iter()
            .enumerate()
            .filter(|(_, m)| m.rebuild_clusters())
        {
            if m.previous != Some(i) || slots.next().is_none_or(|s| s.index != i) {
                return false;
            }
        }
        slots.next().is_none()
    }
    pub fn new(
        data: &Build,
        limits: Limits,
        format: u32,
        micromaps: bool,
        mut size: impl FnMut(Operation) -> Result<[u64; 2]>,
    ) -> Result<Option<Rc<Self>>> {
        let mut cursor = 0;
        let mut vertex_bytes = 0u32;
        let mut scratch = 0;
        let mut slots = Vec::new();
        for (index, m) in data
            .meshes
            .iter()
            .enumerate()
            .filter(|(_, m)| m.rebuild_clusters())
        {
            let triangles = m.indices / 3;
            let count = m.cluster_count();
            let [max_geometry, geometries, n, vertices, total] = if let Some(p) = &m.ray_partition {
                [
                    p.max_base,
                    p.max_geometries,
                    p.max_triangles,
                    p.max_vertices,
                    p.vertices,
                ]
            } else {
                let width = triangles.min(m.cluster_width);
                [(count - 1) * width, 1, width, 3 * width, m.indices]
            };
            if max_geometry > limits.max_geometry
                || n > limits.max_triangles
                || vertices > limits.max_vertices
            {
                return Err(
                    "RTX Mega Geometry triangle base or cluster size exceeds the device limit"
                        .into(),
                );
            }
            let position_offset =
                if m.primitive_id == PrimitiveId::Sequential && m.ray_partition.is_none() {
                    None
                } else {
                    let offset = vertex_bytes;
                    vertex_bytes = total
                        .checked_mul(12)
                        .and_then(|n| vertex_bytes.checked_add(n))
                        .ok_or("RTX Mega Geometry position stream exceeds 4 GiB")?;
                    Some(offset)
                };
            let omm = micromaps && m.pose.as_ref().is_some_and(|p| p.cutout.is_some());
            let clas = Operation {
                kind: 2,
                count,
                omm,
                data: [
                    format,
                    max_geometry,
                    geometries,
                    n,
                    vertices,
                    triangles,
                    total,
                    0,
                ],
                dest: cursor,
                args: 0,
                stride: TRIANGLE_BYTES,
            };
            cursor += u64::from(count) * 8;
            let blas = Operation {
                kind: 1,
                count: 1,
                omm,
                data: [count, count, 0, 0, 0, 0, 0, 0],
                dest: cursor,
                args: 0,
                stride: BOTTOM_BYTES,
            };
            cursor += 8;
            // Explicit destinations give the per-result maximum, and scratch
            // for the entire dispatch. Put the BLAS first for a stable TLAS VA.
            let [c, cw] = size(clas)?;
            let [b, bw] = size(blas)?;
            if c == 0 || b == 0 {
                return Err("empty RTX Mega Geometry prebuild size".into());
            }
            let offset = aligned(b, limits.cluster_alignment)?;
            let stride = aligned(c, limits.cluster_alignment)?;
            let bytes = stride
                .checked_mul(u64::from(count))
                .and_then(|n| n.checked_add(offset))
                .ok_or("RTX Mega Geometry storage overflow")?;
            scratch = scratch.max(cw).max(bw);
            slots.push(Slot {
                index,
                triangles,
                position_offset,
                bytes,
                offset,
                stride,
                clas,
                blas,
            });
        }
        if slots.is_empty() {
            return Ok(None);
        }
        let destinations = cursor;
        cursor += INDEX_BYTES;
        for slot in &mut slots {
            slot.clas.args = cursor;
            cursor += u64::from(slot.clas.count) * TRIANGLE_BYTES;
            slot.blas.args = cursor;
            cursor += BOTTOM_BYTES;
        }
        Ok(Some(Rc::new(Self {
            slots,
            vertex_bytes,
            scratch,
            destinations,
            input_bytes: cursor,
        })))
    }

    pub fn slot(&self, index: usize) -> Option<&Slot> {
        self.slots
            .binary_search_by_key(&index, |s| s.index)
            .ok()
            .map(|i| &self.slots[i])
    }
    pub fn encode(
        &self,
        base: u64,
        packed: u64,
        limits: Limits,
        data: &Build,
        mut get: impl FnMut(usize) -> Source,
    ) -> Result<Vec<u8>> {
        let mut packet = vec![0; usize::try_from(self.input_bytes)?];
        let index_base = base + self.destinations;
        for i in 0..VERTICES {
            packet[self.destinations as usize + i as usize] = i as u8;
        }
        for slot in &self.slots {
            let src = get(slot.index);
            if !src.output.is_multiple_of(limits.bottom_alignment)
                || !(src.output + slot.offset).is_multiple_of(limits.cluster_alignment)
                || src.opacity.is_some() != slot.clas.omm
            {
                return Err(
                    "invalid RTX Mega Geometry destination alignment or opacity binding".into(),
                );
            }
            let (vertices, stride) = slot
                .position_offset
                .map_or((src.vertices, src.stride), |start| {
                    (packed + u64::from(start), 12)
                });
            let [mask, indices] = src.opacity.unwrap_or_default();
            let omm = u32::from(slot.clas.omm);
            for id in 0..slot.clas.count {
                let (label, first, n, start, count, geometry, local, bases) =
                    if let Some(p) = &data.meshes[slot.index].ray_partition {
                        let g = p.groups[id as usize];
                        (
                            g.label,
                            g.first,
                            g.triangles,
                            g.start_vertex,
                            g.vertices,
                            g.base,
                            src.indices + u64::from(g.indices),
                            g.bases.map_or(0, |b| src.indices + u64::from(b)),
                        )
                    } else {
                        let width = slot.clas.data[3];
                        let first = id * width;
                        let n = (slot.triangles - first).min(width);
                        (id, first, n, first * 3, n * 3, first, index_base, 0)
                    };
                let addr = src.output + slot.offset + u64::from(id) * slot.stride;
                put(&mut packet, slot.clas.dest + u64::from(id) * 8, &addr);
                let offset = slot.clas.args + u64::from(id) * TRIANGLE_BYTES;
                let header = [
                    label,
                    0,
                    n | (count << 9) | (1 << 24) | ((2 * omm) << 28),
                    geometry | (1 << 31) | (1 << 30), // opaque, no duplicate any-hit
                    stride << 16,
                    (2 * omm) << 16,
                ];
                let pointers = [
                    local,
                    vertices + u64::from(start) * u64::from(stride),
                    bases,
                    mask,
                    indices + u64::from(2 * first * omm),
                ];
                put(&mut packet, offset, &header);
                put(&mut packet, offset + 24, &pointers);
            }
            put(&mut packet, slot.blas.dest, &src.output);
            // Vulkan requires the stride in bytes. DX12 reserves the same word.
            let stride = if cfg!(feature = "vulkan") { 8u64 } else { 0 };
            put(
                &mut packet,
                slot.blas.args,
                &[
                    u64::from(slot.clas.count) | (stride << 32),
                    base + slot.clas.dest,
                ],
            );
        }
        Ok(packet)
    }
}
fn put<T: bytemuck::Pod>(out: &mut [u8], offset: u64, v: &T) {
    let i = offset as usize;
    out[i..i + size_of::<T>()].copy_from_slice(bytemuck::bytes_of(v));
}
