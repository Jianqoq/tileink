//! Virtualized static geometry. Pages are immutable on the CPU. The camera
//! requests a band around the projected cut. Only complete refinement groups can
//! replace their coarser pieces. GPU commands retain an evicted page until retirement.
use super::super::visibility::Bounds;
use super::{
    Attributes, Mat4, Mesh, NativeContext, NativeError, SceneStats, Vertex, graphics, invalid,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
mod attributes;
mod build;
mod cache;
mod commands;
#[cfg(test)]
mod motion_tests;
mod partition;
#[cfg(test)]
mod projection_tests;
mod repair;
mod select;
mod store;
pub(in crate::native) mod streamed;
#[cfg(test)]
mod tests;

use cache::Cache;
pub(super) use commands::Commands;
pub(super) use select::Page;

struct Cluster {
    bounds: Bounds,
    first: u32,
    count: u32,
    finer: Option<usize>,
}
struct Node {
    bounds: Bounds,
    error: f32,
    indices: Vec<u32>,
    parents: usize,
    clusters: Vec<Cluster>,
}
struct Resident {
    geometry: Rc<graphics::Geometry>,
    last: u64,
    bytes: usize,
    root: bool,
}
/// Each view command may finish out of order. A stale negative receipt must
/// never suppress newer evidence from another instance.
#[derive(Default, Debug)]
pub(in crate::native) struct Demand {
    asked: Cell<u64>,
    visible: Cell<u64>,
    answered: Cell<u64>,
}
impl Demand {
    pub(in crate::native) fn accept(&self, tick: u64, visible: bool) {
        self.answered.set(self.answered.get().max(tick));
        if visible {
            self.visible.set(self.visible.get().max(tick));
        }
    }
    const fn active(&self, tick: u64) -> bool {
        let last = self.visible.get();
        let asked = self.asked.get();
        // Time out the first unanswered request in each sequence. A host can
        // stop consuming readbacks even after reporting an occluded view.
        (last != 0 && tick - last <= 8) || (asked > self.answered.get() && tick - asked >= 3)
    }
}
/// CPU hierarchy built once per rigid mesh, independent of the host ECS.
pub(in crate::native::scene3d) struct Tree {
    store: store::Store,
    demands: Vec<Rc<Demand>>,
    nodes: Vec<Node>,
    cache: RefCell<Cache>,
    frontier: RefCell<select::Frontier>,
}
impl Mesh {
    /// Build a static mesh with a paged camera representation and an exact
    /// fallback for picking, ordered transparency, planar and shadow passes.
    /// # Errors
    /// Rejects invalid vertices, indices and attributes as for `with_attributes`.
    pub fn virtualized(
        ctx: &NativeContext,
        v: &[Vertex],
        i: &[u32],
        a: &[Attributes],
    ) -> Result<Self, NativeError> {
        Self::virtualized_with_budget(ctx, v, i, a, 256 * 1024 * 1024)
    }
    /// Limit extra device bytes for child pages of this mesh, shared by all
    /// instances. A zero budget keeps only roots and exact fallback geometry.
    /// # Errors
    /// Returns validation, page encoding or device upload failures.
    pub fn virtualized_with_budget(
        ctx: &NativeContext,
        v: &[Vertex],
        i: &[u32],
        a: &[Attributes],
        bytes: usize,
    ) -> Result<Self, NativeError> {
        let mut mesh = Self::with_attributes(ctx, v, i, a)?;
        let mut nodes = build::hierarchy(v, i, a)?;
        let store = store::Store::pack(v.len(), &mut nodes)?;
        let cache = RefCell::new(Cache::new(nodes.len(), bytes, mesh.exact()?));
        let demands = std::iter::repeat_with(Rc::default)
            .take(nodes.len())
            .collect();
        mesh.pages = Some(Tree {
            store,
            demands,
            frontier: RefCell::new(select::Frontier::new(&nodes)),
            nodes,
            cache,
        });
        Ok(mesh)
    }
}

#[derive(Debug)]
pub(in crate::native) enum Feedback {
    Shadow {
        output: usize,
        tick: u64,
        counts: Rc<Cell<(u64, [u32; 64])>>,
    },
    Indexed {
        output: usize,
        entries: Vec<(Rc<Demand>, u64)>,
    },
    // All instances share one residency decision per mesh. The GPU unions
    // their positive requests, so a late negative can never cancel a hit.
    Packed {
        output: usize,
        tick: u64,
        meshes: Vec<Rc<[Demand]>>,
    },
}
impl Feedback {
    pub(in crate::native) fn apply(&self, results: &[Vec<u8>]) {
        match self {
            Self::Shadow {
                output,
                tick,
                counts,
            } => {
                if let Some(bytes) = results.get(*output)
                    && bytes.len() == 256
                    && *tick > counts.get().0
                {
                    let mut values = [0; 64];
                    for (value, b) in values.iter_mut().zip(bytes.as_chunks::<4>().0) {
                        *value = u32::from_le_bytes(*b);
                    }
                    counts.set((*tick, values));
                }
            }
            Self::Indexed { output, entries } => {
                if let Some(bits) = results.get(*output) {
                    for ((demand, tick), value) in entries.iter().zip(bits.as_chunks::<4>().0) {
                        demand.accept(*tick, value[0] != 0);
                    }
                }
            }
            Self::Packed {
                output,
                tick,
                meshes,
            } => {
                if let Some(bits) = results.get(*output) {
                    for (id, demand) in meshes.iter().flat_map(|m| m.iter()).enumerate() {
                        if bits
                            .get(id / 8)
                            .is_some_and(|byte| byte & (1 << (id % 8)) != 0)
                        {
                            demand.accept(*tick, true);
                        }
                    }
                }
            }
        }
    }
}
