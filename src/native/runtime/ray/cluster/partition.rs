//! User labels are per original triangle. Keep the original index prefix for
//! raster, ray shading and the conventional BLAS. Append the immutable CLAS
//! gather list, local u8 indices and optional primitive bases to the same upload.
use super::{Rc, Result};
use rustc_hash::FxHashMap;

pub(in crate::native) struct Partition {
    pub(super) groups: Vec<Group>,
    pub(in crate::native) ranges: u32,
    pub(super) vertices: u32,
    pub(super) max_vertices: u32,
    pub(super) max_triangles: u32,
    pub(super) max_geometries: u32,
    pub(super) max_base: u32,
    /// OMMs follow CLAS order. Periodic cards use their phase, other
    /// binary UVs use their complete six-bit triangle code.
    pub(in crate::native) uv_order: Vec<u8>,
}

#[derive(Clone, Copy)]
pub(super) struct Group {
    pub label: u32,
    pub first: u32,
    pub triangles: u32,
    pub start_vertex: u32,
    pub vertices: u32,
    pub base: u32,
    pub indices: u32,
    pub bases: Option<u32>,
}

impl Partition {
    pub(in crate::native) fn create(
        indices: &[u32],
        ids: &[u32],
        opacity_faces: Option<&[u8]>,
    ) -> Result<(Rc<Self>, Vec<u32>)> {
        if ids.is_empty() || ids.len() != indices.len() / 3 {
            return Err("ray clusters require exactly one label per source triangle".into());
        }
        // Sort by original face inside each cluster. Then source >= local and
        // GeometryIndex + PrimitiveIndex recovers source without shader reads.
        let mut order: Vec<_> = (0..ids.len() as u32).collect();
        order.sort_unstable_by_key(|&i| (ids[i as usize], i));
        let mut plan = Self {
            groups: Vec::new(),
            ranges: 0,
            vertices: 0,
            max_vertices: 0,
            max_triangles: 0,
            max_geometries: 0,
            max_base: 0,
            uv_order: Vec::with_capacity(ids.len()),
        };
        let mut stream = indices.to_vec();
        let mut payload = Vec::new();
        let mut table = FxHashMap::default();
        let mut local = Vec::new();
        let mut bases = Vec::new();
        for faces in order.chunk_by(|&a, &b| ids[a as usize] == ids[b as usize]) {
            let label = ids[faces[0] as usize];
            if faces.len() > 256 {
                return Err(format!("ray cluster {label} exceeds 256 triangles").into());
            }
            let start_vertex = plan.vertices;
            let first = plan.uv_order.len() as u32;
            table.clear();
            local.clear();
            bases.clear();
            for (k, &face) in faces.iter().enumerate() {
                let i = face as usize * 3;
                for &v in &indices[i..i + 3] {
                    let id = *table.entry(v).or_insert_with(|| {
                        stream.push(v);
                        plan.vertices += 1;
                        plan.vertices - start_vertex - 1
                    });
                    local.push(u8::try_from(id).map_err(|_| {
                        format!("ray cluster {label} exceeds 256 distinct vertices")
                    })?);
                }
                bases.push(face - k as u32);
                plan.uv_order
                    .push(opacity_faces.map_or((face & 3) as u8, |codes| codes[face as usize]));
            }
            let count = faces.len() as u32;
            let vertices = plan.vertices - start_vertex;
            plan.max_triangles = plan.max_triangles.max(count);
            plan.max_vertices = plan.max_vertices.max(vertices);
            plan.max_base = plan.max_base.max(bases[bases.len() - 1]);
            let index_offset = payload.len();
            local.resize(local.len().next_multiple_of(4), 0);
            payload.extend(
                local
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .copied()
                    .map(u32::from_le_bytes),
            );
            let mut group = Group {
                label,
                first,
                triangles: count,
                start_vertex,
                vertices,
                base: faces[0],
                indices: u32::try_from(index_offset)?,
                bases: None,
            };
            if group.base == bases[bases.len() - 1] {
                bases.truncate(1);
            } else {
                group.base = 0;
                group.bases = Some(u32::try_from(payload.len())?);
                payload.extend_from_slice(&bases);
                bases.dedup();
            }
            plan.max_geometries = plan.max_geometries.max(bases.len() as u32);
            plan.groups.push(group);
        }
        // Indexed position gathers need the range of each cluster, including
        // the final partial one. The table lives after the immutable gather IDs.
        plan.ranges = u32::try_from(stream.len())?;
        for g in &plan.groups {
            stream.extend([g.start_vertex, g.vertices]);
        }
        let tail = stream.len();
        if (tail + payload.len()) > u32::MAX as usize / 4 {
            return Err("combined cluster index stream exceeds 4 GiB".into());
        }
        for group in &mut plan.groups {
            group.indices = (group.indices + tail as u32) * 4;
            group.bases = group.bases.map(|p| (p + tail as u32) * 4);
        }
        stream.extend(payload);
        Ok((Rc::new(plan), stream))
    }
}
