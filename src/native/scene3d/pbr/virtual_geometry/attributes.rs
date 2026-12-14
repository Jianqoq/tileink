//! Costs for attribute-aware edge collapse. Coordinates are local to each
//! reduction, as is the position normalization used by meshoptimizer.
use super::{Attributes, Vertex};

const CHANNELS: usize = 19;

pub(super) fn reduce(
    indices: &[u32],
    view: &meshopt::VertexDataAdapter<'_>,
    vertices: &[Vertex],
    attributes: &[Attributes],
    original: &[u32],
    tolerance: f32,
    error: &mut f32,
) -> Vec<u32> {
    let mut values = Vec::with_capacity(vertices.len() * CHANNELS);
    let mut lo = [f32::INFINITY; CHANNELS];
    let mut hi = [f32::NEG_INFINITY; CHANNELS];
    for (v, &id) in vertices.iter().zip(original) {
        let a = attributes[id as usize];
        let start = values.len();
        values.extend(v.normal);
        values.extend(v.uv);
        values.extend(a.tangent);
        values.extend(a.color);
        values.extend(a.extra_uv.into_iter().flatten());
        for (i, &x) in values[start..].iter().enumerate() {
            lo[i] = lo[i].min(x);
            hi[i] = hi[i].max(x);
        }
    }
    // A unit normal change is significant even at a small fraction of the
    // group's width. Keep UV pairs isotropic and bound the cost of tiling.
    let mut weights = [0.08; CHANNELS];
    // Tangent direction is a unit vector like the normal. Its fourth
    // component selects a mirrored or generated basis, not an angle.
    weights[8] = 0.25;
    // One normalized color or alpha step can be the entire painted
    // signal on a flat patch. Do not let regularization erase it.
    weights[9..13].fill(0.25);
    for i in [3, 13, 15, 17] {
        let range = (hi[i] - lo[i]).max(hi[i + 1] - lo[i + 1]);
        weights[i..i + 2].fill(0.5 / range.max(0.125));
    }
    // Zero weights let meshoptimizer skip constant attributes entirely.
    for i in 0..CHANNELS {
        if hi[i] <= lo[i] {
            weights[i] = 0.;
        }
    }
    meshopt::simplify_with_attributes_and_locks(
        indices,
        view,
        &values,
        &weights,
        size_of::<[f32; CHANNELS]>(),
        &vec![false; vertices.len()],
        indices.len() / 6 * 3,
        tolerance,
        meshopt::SimplifyOptions::LockBorder | meshopt::SimplifyOptions::Regularize,
        Some(error),
    )
}
