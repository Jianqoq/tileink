//! Native 3D frame scheduling by declared resource inputs and outputs.
//!
//! Falcor 9.0 is the reference for output reachability and topological
//! scheduling. This Rust implementation uses Tileink's resource declarations.
//! See docs/native/hybrid-rendering.md for the source and integration.
//! The native recorder owns GPU barriers, physical allocations and fences.
use crate::NativeError;
use rustc_hash::{FxHashMap, FxHashSet};
use std::{cmp::Reverse, collections::BinaryHeap, hash::Hash};

/// A pass handle within the graph that created it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PassId(usize);

/// Logical indices in the compiled schedule. Exported resources remain live
/// through the end of the schedule.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResourceLifetime {
    pub first: usize,
    pub last: usize,
}

struct Pass<P, R> {
    payload: P,
    reads: Vec<R>,
    writes: Vec<R>,
}

/// Declares frame work independently of a particular renderer or GPU API.
///
/// A read uses either an import or the single producer of that resource.
/// Create a new logical resource for a new version of an in-place attachment.
pub struct RenderGraph<P, R> {
    passes: Vec<Pass<P, R>>,
    imports: FxHashSet<R>,
    execution_edges: Vec<(PassId, PassId)>,
}

pub struct CompiledGraph<P, R> {
    schedule: Vec<P>,
    lifetimes: FxHashMap<R, ResourceLifetime>,
}

impl<P, R: Eq + Hash> CompiledGraph<P, R> {
    #[must_use]
    pub fn passes(&self) -> &[P] {
        &self.schedule
    }

    #[must_use]
    pub fn lifetime(&self, resource: &R) -> Option<ResourceLifetime> {
        self.lifetimes.get(resource).copied()
    }
}

fn invalid(reason: &str) -> NativeError {
    NativeError::Recording(reason.into())
}

impl<P, R: Copy + Eq + Hash> RenderGraph<P, R> {
    pub fn new(imports: impl IntoIterator<Item = R>) -> Self {
        Self {
            passes: Vec::new(),
            imports: imports.into_iter().collect(),
            execution_edges: Vec::new(),
        }
    }

    pub fn add_pass(
        &mut self,
        payload: P,
        reads: impl IntoIterator<Item = R>,
        writes: impl IntoIterator<Item = R>,
    ) -> PassId {
        let id = PassId(self.passes.len());
        self.passes.push(Pass {
            payload,
            reads: reads.into_iter().collect(),
            writes: writes.into_iter().collect(),
        });
        id
    }

    /// Both passes participate even if they contribute no exported resource.
    pub fn add_execution_edge(&mut self, before: PassId, after: PassId) {
        self.execution_edges.push((before, after));
    }

    /// # Errors
    /// Rejects invalid execution edges, multiple writers, missing inputs of
    /// participating passes, missing exports, or participating cycles.
    pub fn compile(self, exports: &[R]) -> Result<CompiledGraph<P, R>, NativeError> {
        let n = self.passes.len();
        let mut producer = FxHashMap::default();
        for (i, pass) in self.passes.iter().enumerate() {
            for &r in &pass.writes {
                if self.imports.contains(&r) || producer.insert(r, i).is_some() {
                    return Err(invalid("3D render graph resource has multiple producers"));
                }
            }
        }

        let mut incoming = vec![Vec::new(); n];
        let mut missing = vec![false; n];
        for (i, pass) in self.passes.iter().enumerate() {
            for r in &pass.reads {
                if let Some(&from) = producer.get(r) {
                    incoming[i].push(from);
                } else if !self.imports.contains(r) {
                    missing[i] = true;
                }
            }
        }

        // Falcor seeds backwards reachability with marked outputs and the
        // endpoints of explicit execution edges, then orders the live passes.
        let mut pending = Vec::new();
        for r in exports {
            if let Some(&i) = producer.get(r) {
                pending.push(i);
            } else if !self.imports.contains(r) {
                return Err(invalid("3D render graph output has no producer"));
            }
        }
        for (PassId(before), PassId(after)) in self.execution_edges {
            if before >= n || after >= n || before == after {
                return Err(invalid("invalid 3D render graph execution edge"));
            }
            incoming[after].push(before);
            pending.extend([before, after]);
        }

        let mut live = vec![false; n];
        while let Some(i) = pending.pop() {
            if !std::mem::replace(&mut live[i], true) {
                if missing[i] {
                    return Err(invalid("missing input for a live 3D render graph pass"));
                }
                pending.extend(&incoming[i]);
            }
        }

        let mut outgoing = vec![Vec::new(); n];
        let mut outstanding = vec![0; n];
        let mut ready = BinaryHeap::new();
        let live_count = live.iter().filter(|&&keep| keep).count();
        for i in (0..n).filter(|&i| live[i]) {
            outstanding[i] = incoming[i].len();
            if outstanding[i] == 0 {
                ready.push(Reverse(i));
            }
            for &from in &incoming[i] {
                outgoing[from].push(i);
            }
        }

        // Registration order breaks ties only between independent passes.
        let mut passes: Vec<_> = self.passes.into_iter().map(Some).collect();
        let mut schedule = Vec::with_capacity(live_count);
        let mut lifetimes = FxHashMap::<R, ResourceLifetime>::default();
        while let Some(Reverse(i)) = ready.pop() {
            let pass = passes[i]
                .take()
                .ok_or_else(|| invalid("3D render graph scheduled a pass twice"))?;
            let step = schedule.len();
            for r in pass.reads.into_iter().chain(pass.writes) {
                lifetimes
                    .entry(r)
                    .and_modify(|usage| usage.last = step)
                    .or_insert(ResourceLifetime {
                        first: step,
                        last: step,
                    });
            }
            schedule.push(pass.payload);
            for &to in &outgoing[i] {
                outstanding[to] -= 1;
                if outstanding[to] == 0 {
                    ready.push(Reverse(to));
                }
            }
        }
        if schedule.len() != live_count {
            return Err(invalid("cycle in active 3D render graph"));
        }
        let end = schedule.len();
        for &r in exports {
            lifetimes
                .entry(r)
                .and_modify(|usage| usage.last = end)
                .or_insert(ResourceLifetime {
                    first: 0,
                    last: end,
                });
        }
        Ok(CompiledGraph {
            schedule,
            lifetimes,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_graph_3d_orders_dependencies_and_prunes_unconsumed_outputs() {
        let mut graph = RenderGraph::new(["scene"]);
        graph.add_pass("display", ["hdr"], ["screen"]);
        graph.add_pass("unused debug", ["unavailable"], ["diagnostic"]);
        graph.add_pass("lighting", ["depth"], ["hdr", "motion"]);
        graph.add_pass("geometry", ["scene"], ["depth"]);
        let compiled = graph.compile(&["screen"]).unwrap();
        assert_eq!(compiled.passes(), ["geometry", "lighting", "display"]);
        assert_eq!(
            compiled.lifetime(&"depth"),
            Some(ResourceLifetime { first: 0, last: 1 })
        );
        assert_eq!(
            compiled.lifetime(&"screen"),
            Some(ResourceLifetime { first: 2, last: 3 })
        );
        assert_eq!(compiled.lifetime(&"diagnostic"), None);
    }

    #[test]
    fn render_graph_3d_keeps_executed_side_effects_and_rejects_bad_dependencies() {
        let mut graph = RenderGraph::new(["import"]);
        let later = graph.add_pass("consume side effect", [], []);
        let first = graph.add_pass("external write", ["import"], []);
        graph.add_execution_edge(first, later);
        assert_eq!(
            graph.compile(&[]).unwrap().passes(),
            ["external write", "consume side effect"]
        );

        let mut graph = RenderGraph::new([]);
        graph.add_pass("a", ["b"], ["a"]);
        graph.add_pass("b", ["a"], ["b"]);
        assert!(graph.compile(&["a"]).is_err());

        let mut graph = RenderGraph::new([]);
        graph.add_pass("a", ["missing"], ["a"]);
        assert!(graph.compile(&["a"]).is_err());
    }
}
