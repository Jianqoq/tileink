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
const TEMPLATE_BYTES: u64 = 72;
const INSTANTIATE_BYTES: u64 = 32;
pub(in crate::native) const BUILD: u32 = 2;
pub(in crate::native) const TEMPLATE: u32 = 3;
pub(in crate::native) const INSTANTIATE: u32 = 4;

pub(in crate::native) struct Resident {
    pub state: Rc<super::super::buffer::State>,
    pub address: u64,
    pub bottom: u64,
}
impl super::Bottom {
    pub(in crate::native::runtime) fn clustered(
        handle: super::NativeBottom,
        slot: &Slot,
        pool: &Rc<super::super::residency::Budget>,
        bottom: u64,
        allocate: impl FnOnce(u32) -> Result<(super::super::buffer::Allocation, u64)>,
    ) -> Result<Rc<Self>> {
        let animation = if let Some(layout) = slot.animation {
            let (allocation, address) = allocate(layout.size)?;
            Some(Box::new(Resident {
                state: Rc::new(super::super::buffer::State {
                    allocation,
                    size: layout.size,
                    initialized: std::cell::Cell::new(false),
                }),
                address,
                bottom,
            }))
        } else {
            None
        };
        let reservation = super::super::residency::Reservation::default();
        reservation.account(
            pool,
            slot.bytes + slot.animation.map_or(0, |a| u64::from(a.size)),
        );
        Ok(Rc::new(Self {
            _reservation: reservation,
            handle,
            bytes: slot.bytes,
            scratch: 0,
            animation,
            compact_size: std::cell::Cell::new(None),
        }))
    }
}

/// Positions persist across submissions. The counter, compacted CLAS addresses
/// and instantiation descriptors are produced on the GPU for this pose only.
#[derive(Clone, Copy)]
pub(in crate::native) struct Animation {
    pub templates: u64,
    pub template_stride: u32,
    pub destinations: u32,
    pub args: u32,
    pub size: u32,
    pub create: Option<Operation>,
    pub initial: bool,
    pub records: Option<u32>,
}
impl Animation {
    pub const fn counter(self) -> u32 {
        self.size - 8
    }
}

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
        self.clustered && self.cached.is_none() && (self.previous.is_none() || self.refresh)
    }
}

#[derive(Clone, Copy, Debug)]
pub(in crate::native) struct Limits {
    pub scratch_alignment: u64,
    pub cluster_alignment: u64,
    pub template_alignment: u64,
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

pub(in crate::native) struct Slot {
    pub index: usize,
    pub triangles: u32,
    pub position_offset: Option<u32>,
    pub bytes: u64,
    offset: u64,
    stride: u64,
    pub animation: Option<Animation>,
    // Direct CLAS descriptors for micromapped meshes are uploaded only
    // at initial construction. They use the same immutable native ABI.
    pub seeds: std::cell::OnceCell<Vec<u8>>,
    pub clas: Operation,
    pub blas: Operation,
}
impl Slot {
    pub fn operations(&self) -> impl Iterator<Item = Operation> {
        self.animation
            .and_then(|a| a.create)
            .into_iter()
            .chain([self.clas, self.blas])
    }
    // Explicit destinations, argument array, and optional indirect count.
    // A normals-only update skips both the CLAS and its enclosing BLAS.
    pub fn command(&self, packet: u64, op: Operation, resident: Option<&Resident>) -> [u64; 3] {
        let mut addresses = [packet + op.dest, packet + op.args, 0];
        if let (Some(layout), Some(p)) = (self.animation, resident) {
            let count = p.address + u64::from(layout.counter());
            if matches!(op.kind, BUILD | INSTANTIATE) {
                addresses = [
                    p.address + u64::from(layout.destinations),
                    p.address + u64::from(layout.args),
                    count,
                ];
            } else if op.kind == self.blas.kind {
                addresses[2] = count + 4;
            }
        }
        addresses
    }
    pub fn shader_addresses(&self, resident: &Resident) -> [u64; 3] {
        [
            resident.address,
            resident.bottom + self.offset,
            resident.bottom + self.animation.map_or(0, |a| a.templates),
        ]
    }
    pub const fn clas_stride(&self) -> u64 {
        self.stride
    }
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
        // The scratch positions named in a static build packet are
        // released at retirement. Only persistent pose packets can recur.
        if self.vertex_bytes > 0
            || self
                .slots
                .iter()
                .any(|s| s.animation.is_some_and(|a| a.initial))
        {
            return false;
        }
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
            let posed = m.pose.is_some();
            let position_offset = if posed {
                Some(0)
            } else if m.primitive_id == PrimitiveId::Sequential && m.ray_partition.is_none() {
                None
            } else {
                let offset = vertex_bytes;
                vertex_bytes = total
                    .checked_mul(12)
                    .and_then(|n| vertex_bytes.checked_add(n))
                    .ok_or("RTX Mega Geometry position stream exceeds 4 GiB")?;
                Some(offset)
            };
            let omm = micromaps && m.cutout.is_some();
            // Keep native micromap descriptors on the direct build path.
            // Reinstantiating them from templates increased traversal time.
            // Position changes still compact to just the affected clusters.
            let templates = posed && !omm;
            let clas = Operation {
                kind: if templates { INSTANTIATE } else { BUILD },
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
                stride: if templates {
                    INSTANTIATE_BYTES
                } else {
                    TRIANGLE_BYTES
                },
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
            let mut bytes = stride
                .checked_mul(u64::from(count))
                .and_then(|n| n.checked_add(offset))
                .ok_or("RTX Mega Geometry storage overflow")?;
            scratch = scratch.max(cw).max(bw);
            let animation = if posed {
                let (templates, ts, create) = if templates {
                    // The template is allocated with its CLAS. Rebuilding the
                    // topology or opacity micromap invalidates both together.
                    let build = Operation {
                        kind: TEMPLATE,
                        dest: cursor,
                        stride: TEMPLATE_BYTES,
                        ..clas
                    };
                    let [t, tw] = size(build)?;
                    if t == 0 {
                        return Err("empty RTX template prebuild size".into());
                    }
                    let templates = aligned(bytes, limits.template_alignment)?;
                    let ts = aligned(t, limits.template_alignment)?;
                    bytes = ts
                        .checked_mul(u64::from(count))
                        .and_then(|n| n.checked_add(templates))
                        .ok_or("RTX template storage overflow")?;
                    let create = m.previous.is_none().then(|| {
                        scratch = scratch.max(tw);
                        cursor += u64::from(count) * 8;
                        build
                    });
                    (templates, ts, create)
                } else {
                    (0, 0, None)
                };
                let dest = aligned(u64::from(total) * 12, 8)?;
                let args = dest + u64::from(count) * 8;
                let mut end = args + u64::from(count) * clas.stride;
                let records = if omm {
                    let start = u32::try_from(end)?;
                    end += u64::from(count) * TRIANGLE_BYTES + INDEX_BYTES;
                    Some(start)
                } else {
                    None
                };
                Some(Animation {
                    initial: m.previous.is_none(),
                    records,
                    templates,
                    template_stride: u32::try_from(ts)?,
                    destinations: u32::try_from(dest)?,
                    args: u32::try_from(args)?,
                    // Two GPU counts, one for CLAS, one for the enclosing BLAS.
                    size: u32::try_from(end + 8)?,
                    create,
                })
            } else {
                None
            };
            slots.push(Slot {
                index,
                triangles,
                position_offset,
                seeds: std::cell::OnceCell::new(),
                bytes,
                offset,
                stride,
                animation,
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
            if let Some(animation) = &mut slot.animation {
                if let Some(build) = &mut animation.create {
                    build.args = cursor;
                    cursor += u64::from(build.count) * build.stride;
                }
            } else {
                slot.clas.args = cursor;
                cursor += u64::from(slot.clas.count) * TRIANGLE_BYTES;
            }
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
            let (vertices, stride) = match (slot.animation, slot.position_offset) {
                (Some(_), _) => (src.vertices, 12),
                (_, Some(start)) => (packed + u64::from(start), 12),
                _ => (src.vertices, src.stride),
            };
            let [mask, indices] = src.opacity.unwrap_or_default();
            let omm = u32::from(slot.clas.omm);
            let mut seeds = Vec::new();
            let mut index_base = index_base;
            if let Some(a) = slot.animation
                && a.initial
                && let Some(start) = a.records
            {
                let bytes = u64::from(slot.clas.count) * TRIANGLE_BYTES;
                seeds.resize(usize::try_from(bytes)?, 0);
                // Implicit corner indices must remain alive across plan
                // changes, so retain the identity pattern with the records.
                index_base = vertices + u64::from(start) + bytes;
                seeds.extend((0..VERTICES).map(|i| i as u8));
            }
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
                let (dst, op) = if let Some(a) = slot.animation {
                    if !a.initial {
                        continue;
                    }
                    if let Some(build) = a.create {
                        let template =
                            src.output + a.templates + u64::from(id) * u64::from(a.template_stride);
                        put(&mut packet, build.dest + u64::from(id) * 8, &template);
                        // The zero-initialized final word leaves the bounding box
                        // unrestricted. A later pose may move beyond the bind AABB.
                        (&mut packet, build)
                    } else {
                        (&mut seeds, slot.clas)
                    }
                } else {
                    (&mut packet, slot.clas)
                };
                let offset = op.args + u64::from(id) * op.stride;
                let header = [
                    if label == u32::MAX { id } else { label },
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
                put(dst, offset, &header);
                put(dst, offset + 24, &pointers);
            }
            if !seeds.is_empty() {
                slot.seeds
                    .set(seeds)
                    .map_err(|_| "duplicate CLAS records")?;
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
