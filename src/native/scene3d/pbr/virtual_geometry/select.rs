//! Select complete refinement groups on a DAG, coarse to fine. A single
//! finer page can replace pieces in several parent draws. Its availability,
//! bounds and error must be shared by every one of those draws.
use super::{
    Cluster, Demand, Mat4, NativeContext, NativeError, Node, SceneStats, Tree, graphics, invalid,
};
use std::{collections::BinaryHeap, rc::Rc};

#[derive(Clone, Copy)]
pub(super) struct Metric {
    pub bounds: super::Bounds,
    pub error: f32,
}
impl Node {
    const fn metric(&self) -> Metric {
        Metric {
            bounds: self.bounds,
            error: self.error,
        }
    }
    pub(super) fn spans(&self) -> impl Iterator<Item = &[Cluster]> {
        self.clusters.chunk_by(|a, b| a.finer == b.finer)
    }
}

pub(super) struct Span<'a> {
    pub clusters: &'a [Cluster],
    pub refine: Option<Metric>,
    pub probe: Option<(Rc<Demand>, u64)>,
}
pub(in crate::native::scene3d::pbr) struct Page<'a> {
    pub(super) geometry: Rc<graphics::Geometry>,
    pub(super) parent: Option<Metric>,
    pub(super) count: u32,
    pub(super) spans: Vec<Span<'a>>,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Cut {
    #[default]
    Coarse,
    Missing,
    Compare,
    Fine,
}
impl Cut {
    // Outside this small overlap both CPU and shader agree on the
    // projected level. Inside it both spans use the same GPU comparison.
    fn needed(error: f32, tolerance: f32) -> Self {
        if error < tolerance * 0.97 {
            Self::Coarse
        } else if error > tolerance * 1.03 {
            Self::Fine
        } else {
            Self::Compare
        }
    }
    const fn open(self) -> bool {
        matches!(self, Self::Compare | Self::Fine)
    }
}

// Refinements form a DAG. Visit only nodes unlocked by this view, in the
// original reverse topological order (important for depth ties and paging).
// The scratch space belongs to the tree and is reused across its instances.
pub(super) struct Frontier {
    roots: Vec<usize>,
    ready: BinaryHeap<usize>,
    incoming: Vec<usize>,
    touched: Vec<usize>,
    cuts: Vec<Cut>,
    active: Vec<usize>,
}

impl Frontier {
    pub fn new(nodes: &[Node]) -> Self {
        Self {
            roots: nodes
                .iter()
                .enumerate()
                .filter_map(|(i, n)| (n.parents == 0).then_some(i))
                .collect(),
            ready: BinaryHeap::new(),
            incoming: vec![0; nodes.len()],
            touched: Vec::new(),
            cuts: vec![Cut::Coarse; nodes.len()],
            active: Vec::new(),
        }
    }

    fn begin(&mut self) {
        // Reset partial arrivals too, including those left by a failed upload.
        for id in self.touched.drain(..) {
            self.incoming[id] = 0;
            self.cuts[id] = Cut::Coarse;
        }
        self.active.clear();
        self.ready.clear();
        self.ready.extend(self.roots.iter().copied());
    }

    fn arrive(&mut self, child: usize, parents: usize) {
        if self.incoming[child] == 0 {
            self.touched.push(child);
        }
        self.incoming[child] += 1;
        if self.incoming[child] == parents {
            self.ready.push(child);
        }
    }
}

impl Tree {
    pub(in crate::native::scene3d::pbr) fn request(
        &self,
        ctx: &NativeContext,
        clip: Mat4,
        size: [u32; 2],
        tolerance: f32,
        frame: u64,
        stats: &mut SceneStats,
    ) -> Result<Vec<Page<'_>>, NativeError> {
        let mut cache = self.cache.borrow_mut();
        cache.begin(frame, &self.store, stats);
        let mut walk = self.frontier.borrow_mut();
        walk.begin();
        while let Some(id) = walk.ready.pop() {
            let node = &self.nodes[id];
            let Some(scale) = node.bounds.projected_scale(clip, size) else {
                continue;
            };
            let root = node.parents == 0;
            if root {
                cache.fetch(id, &self.store, true, ctx, stats)?;
                walk.cuts[id] = Cut::Fine;
            } else {
                let score = scale * node.error;
                let cut = Cut::needed(score, tolerance);
                if !cut.open() {
                    continue;
                }
                let demand = &self.demands[id];
                let resident = cache.pages[id].is_some();
                let loading = cache.pending(id);
                // A coarse piece may be hidden while a shared descendant
                // extends into another visible parent. Resolve dependencies
                // conservatively. Only terminal pages can trust a local miss.
                let dependency = node.clusters[0].finer.is_some();
                let wanted = resident || loading || dependency || demand.active(cache.tick);
                if !wanted && self.store.bytes(id) <= cache.limit() {
                    if demand.asked.get() <= demand.answered.get() {
                        demand.asked.set(cache.tick);
                    }
                    walk.cuts[id] = Cut::Missing;
                }
                if !wanted
                    || !cache.room(id, &self.store, stats)
                    || !cache.fetch(id, &self.store, false, ctx, stats)?
                {
                    stats.page_fallbacks += 1;
                    if wanted
                        && !resident
                        && !loading
                        && cache.pending(id)
                        && demand.visible.get() != 0
                    {
                        stats.page_feedback += 1;
                    }
                    continue;
                }
                walk.cuts[id] = cut;
            }
            walk.active.push(id);
            for span in node.spans() {
                if let Some(child) = span[0].finer {
                    walk.arrive(child, self.nodes[child].parents);
                }
            }
        }

        let mut pages = Vec::new();
        let cuts = &walk.cuts;
        for &id in &walk.active {
            let node = &self.nodes[id];
            let mut spans = Vec::new();
            for clusters in node.spans() {
                let mut span = Span {
                    clusters,
                    refine: None,
                    probe: None,
                };
                if let Some(child) = clusters[0].finer {
                    match cuts[child] {
                        Cut::Fine => continue,
                        Cut::Compare => span.refine = Some(self.nodes[child].metric()),
                        Cut::Missing => {
                            span.probe = Some((Rc::clone(&self.demands[child]), cache.tick));
                        }
                        Cut::Coarse => {}
                    }
                }
                stats.meshlets += clusters.len();
                stats.meshlet_commands += clusters.len().div_ceil(2);
                spans.push(span);
            }
            if !spans.is_empty() {
                let entry = cache.pages[id]
                    .as_ref()
                    .ok_or_else(|| invalid("missing active geometry page"))?;
                pages.push(Page {
                    geometry: Rc::clone(&entry.geometry),
                    parent: (cuts[id] == Cut::Compare).then(|| node.metric()),
                    count: self.store.count(id),
                    spans,
                });
            }
        }
        stats.virtual_pages += pages.len();
        Ok(pages)
    }
}

#[test]
fn both_sides_use_gpu_comparison_near_the_transition() {
    assert!(Cut::needed(1., 1.) == Cut::Compare);
    assert!(Cut::needed(0.99, 1.) == Cut::Compare);
    assert!(Cut::needed(1.01, 1.) == Cut::Compare);
    assert!(Cut::needed(0., 1.) == Cut::Coarse);
    assert!(Cut::needed(f32::INFINITY, 1.) == Cut::Fine);
    assert!(!Cut::Missing.open());
}

#[test]
fn a_second_view_does_not_inherit_partial_arrivals_or_a_previous_cut() {
    let mut walk = Frontier {
        roots: vec![8, 9],
        ready: BinaryHeap::new(),
        incoming: vec![0; 10],
        touched: Vec::new(),
        cuts: vec![Cut::Coarse; 10],
        active: Vec::new(),
    };
    walk.begin();
    assert_eq!(walk.ready.pop(), Some(9));
    walk.arrive(5, 2);
    walk.arrive(4, 1);
    walk.cuts[4] = Cut::Missing;
    // Start another view while nodes are still queued, as after a recording error.
    walk.begin();
    assert!(walk.cuts[4] == Cut::Coarse);
    walk.arrive(5, 2);
    assert_eq!(walk.ready.pop(), Some(9));
    assert_eq!(walk.ready.pop(), Some(8));
    assert!(walk.ready.is_empty());
    walk.arrive(5, 2);
    assert_eq!(walk.ready.pop(), Some(5));
}
