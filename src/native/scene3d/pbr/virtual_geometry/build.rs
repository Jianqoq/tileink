//! A node owns one complete refinement group. Its simplified representation
//! can be split between several coarser nodes. Partition anew at each level
//! to release former group borders without moving a live cut's boundary.
use super::{
    Attributes, Bounds, Cluster, NativeError, Node, Vertex, attributes, invalid,
    partition::{self, Piece},
};
use crate::native::scene3d::MegaGeometrySettings;
use rayon::prelude::*;
use rustc_hash::FxHashMap;

fn reduce(
    vertices: &[Vertex],
    attributes: &[Attributes],
    scale: f32,
    id: usize,
    node: &mut Node,
    settings: MegaGeometrySettings,
) -> Result<Vec<Piece>, String> {
    if node.clusters.len() < 2 {
        return Ok(Vec::new());
    }
    let mut remap = FxHashMap::default();
    let mut original = Vec::new();
    let mut local = Vec::new();
    let dense: Vec<_> = node
        .indices
        .iter()
        .map(|&index| {
            *remap.entry(index).or_insert_with(|| {
                local.push(vertices[index as usize]);
                original.push(index);
                original.len() as u32 - 1
            })
        })
        .collect();
    let view =
        meshopt::VertexDataAdapter::new(bytemuck::cast_slice(&local), size_of::<Vertex>(), 0)
            .map_err(|e| e.to_string())?;
    let extent = meshopt::simplify_scale(&view);
    if extent <= 0. || !extent.is_finite() {
        return Ok(Vec::new());
    }
    let mut residual = 0.;
    let mut reduced = attributes::reduce(
        &dense,
        &view,
        &local,
        attributes,
        &original,
        (0.05 * scale / extent).min(1.),
        &mut residual,
    );
    // Locked borders or hard seams may prevent a worthwhile reduction.
    // Keep this node as a root, even if adjacent groups can continue.
    if reduced.is_empty()
        || reduced.len() >= dense.len() * 3 / 4
        || !residual.is_finite()
        || !super::repair::stabilize(&local, &mut reduced, extent)
    {
        return Ok(Vec::new());
    }
    let prior = node.error;
    // Successive collapses may move the same surface in the same
    // direction. Add the linear errors instead of assuming independence.
    let error = (prior + residual.max(f32::EPSILON) * extent).max(prior.next_up());
    if !error.is_finite() {
        return Ok(Vec::new());
    }
    node.error = error;
    Ok(partition::cluster(
        &reduced,
        &view,
        Some(&original),
        Some(id),
        settings,
    ))
}

fn page(vertices: &[Vertex], pieces: Vec<Piece>, nodes: &mut [Node]) -> Node {
    let mut indices = Vec::with_capacity(pieces.iter().map(|p| p.indices.len()).sum());
    let mut clusters = Vec::with_capacity(pieces.len());
    for piece in pieces {
        clusters.push(Cluster {
            bounds: Bounds::from_indexed(vertices, &piece.indices),
            first: indices.len() as u32,
            count: piece.indices.len() as u32,
            finer: piece.source,
        });
        indices.extend(piece.indices);
    }
    let mut bounds = Bounds::from_indexed(vertices, &indices);
    let mut error = 0f32;
    for span in clusters.chunk_by(|a, b| a.finer == b.finer) {
        if let Some(id) = span[0].finer {
            let finer = &mut nodes[id];
            finer.parents += 1;
            bounds = bounds.union(finer.bounds);
            error = error.max(finer.error);
        }
    }
    Node {
        bounds,
        error,
        indices,
        parents: 0,
        clusters,
    }
}

pub(super) fn hierarchy(
    vertices: &[Vertex],
    source: &[u32],
    attributes: &[Attributes],
    settings: MegaGeometrySettings,
) -> Result<Vec<Node>, NativeError> {
    let view =
        meshopt::VertexDataAdapter::new(bytemuck::cast_slice(vertices), size_of::<Vertex>(), 0)
            .map_err(|e| invalid(&e.to_string()))?;
    let welded = meshopt::generate_position_remap(&view);
    let scale = meshopt::simplify_scale(&view);
    let mut pieces = partition::cluster(source, &view, None, None, settings);
    let mut nodes = Vec::new();
    while !pieces.is_empty() {
        let start = nodes.len();
        for group in partition::groups(vertices, &welded, pieces, settings)? {
            let node = page(vertices, group, &mut nodes);
            nodes.push(node);
        }
        // Indexed collect keeps the hierarchy deterministic across worker counts.
        let next = nodes[start..]
            .par_iter_mut()
            .enumerate()
            .map(|(i, node)| reduce(vertices, attributes, scale, start + i, node, settings))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| invalid(&e))?;
        pieces = next.into_iter().flatten().collect();
    }
    Ok(nodes)
}
