//! Build the adjacency graph on undirected geometric edges. A mere point
//! contact does not connect two meshlets. Coincident positions across UV
//! seams share topology for partitioning only, never for rendering.
use super::{NativeError, Vertex, invalid};
use rustc_hash::FxHashMap;

use crate::native::scene3d::MegaGeometrySettings;

pub(super) struct Piece {
    pub source: Option<usize>,
    pub indices: Vec<u32>,
}

pub(super) fn cluster(
    indices: &[u32],
    view: &meshopt::VertexDataAdapter<'_>,
    remap: Option<&[u32]>,
    source: Option<usize>,
    settings: MegaGeometrySettings,
) -> Vec<Piece> {
    // Flex follows connectivity on the dense input. Recluster each reduced
    // surface in its own local index space to avoid whole-mesh scratch.
    let (vertices, min, max) = settings.meshlet_limits(64);
    let meshlets = if source.is_some() {
        meshopt::build_meshlets_spatial(indices, view, vertices, min, max, 0.5)
    } else {
        meshopt::build_meshlets_flex(indices, view, vertices, min, max, 0., 2.)
    };
    let mut pieces = Vec::with_capacity(meshlets.len());
    for m in meshlets.iter() {
        for part in m.triangles.chunks(3 * settings.cluster_triangles as usize) {
            pieces.push(Piece {
                source,
                indices: part
                    .iter()
                    .map(|&i| {
                        let local = m.vertices[i as usize];
                        remap.map_or(local, |original| original[local as usize])
                    })
                    .collect(),
            });
        }
    }
    pieces
}

pub(super) fn groups(
    vertices: &[Vertex],
    welded: &[u32],
    pieces: Vec<Piece>,
    settings: MegaGeometrySettings,
) -> Result<Vec<Vec<Piece>>, NativeError> {
    let target = settings.cluster_group_size as usize;
    if pieces.len() <= target {
        return Ok(vec![pieces]);
    }
    let mut edges = FxHashMap::default();
    let mut points = Vec::new();
    let mut counts = Vec::with_capacity(pieces.len());
    let mut ids = Vec::new();
    let mut local = Vec::with_capacity(settings.cluster_triangles as usize * 3);
    for p in &pieces {
        local.clear();
        for tri in p.indices.as_chunks::<3>().0 {
            let [a, b, c] = tri.map(|v| welded[v as usize]);
            for (u, v) in [(a, b), (b, c), (c, a)] {
                if u != v {
                    local.push((u.min(v), u.max(v)));
                }
            }
        }
        local.sort_unstable();
        let start = ids.len();
        for run in local.chunk_by(|a, b| a == b) {
            if run.len() != 1 {
                continue;
            }
            let (a, b) = run[0];
            let id = *edges.entry((a, b)).or_insert_with(|| {
                let id = points.len() as u32;
                let midpoint: [f32; 3] = std::array::from_fn(|k| {
                    f32::midpoint(
                        vertices[a as usize].position[k],
                        vertices[b as usize].position[k],
                    )
                });
                points.push(midpoint);
                id
            });
            ids.push(id);
        }
        // A closed component or degenerate input may have no boundary.
        if start == ids.len() {
            ids.push(points.len() as u32);
            points.push(vertices[p.indices[0] as usize].position);
        }
        counts.push((ids.len() - start) as u32);
    }
    let view =
        meshopt::VertexDataAdapter::new(bytemuck::cast_slice(&points), size_of::<[f32; 3]>(), 0)
            .map_err(|e| invalid(&e.to_string()))?;
    let mut labels = vec![0; pieces.len()];
    let n = meshopt::partition_clusters_with_positions(&mut labels, &ids, &counts, &view, target);
    let mut result: Vec<Vec<Piece>> = std::iter::repeat_with(Vec::new).take(n).collect();
    // Stable order keeps pieces from the same finer group contiguous, even
    // when siblings are distributed across several different new groups.
    for (piece, id) in pieces.into_iter().zip(labels) {
        result[id as usize].push(piece);
    }
    Ok(result)
}
