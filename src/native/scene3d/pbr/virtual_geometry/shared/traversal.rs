//! The refinement graph is a DAG, not a tree: a page may have more than
//! one parent. Build a separate wide spatial tree for projection tests. No
//! setting can truncate DAG edges or remove off-camera ray geometry.
use super::{Bounds, Mat4, Motion, Node, Vec3};
use std::ops::Range;

struct Branch {
    bounds: Bounds,
    error: f32,
    pages: Range<usize>,
    // DFS order. Jump past the entire subtree when its bound is decisive.
    end: usize,
}

pub(super) struct Tree {
    ids: Vec<usize>,
    branches: Vec<Branch>,
}

impl Tree {
    pub fn build(nodes: &[Node], width: usize) -> Self {
        let mut ids: Vec<_> = (0..nodes.len())
            .filter(|&i| nodes[i].parents != 0)
            .collect();
        let mut branches = Vec::new();
        if !ids.is_empty() {
            build(nodes, &mut ids, 0, width, &mut branches);
        }
        Self { ids, branches }
    }

    pub fn refine(
        &self,
        nodes: &[Node],
        clip: Mat4,
        size: [u32; 2],
        pixels: f32,
        motion: Motion,
        open: &mut [bool],
    ) {
        let deformation = (motion.hi - motion.lo).length();
        let moved = |bounds: Bounds| {
            let [lo, hi] = bounds.extents().map(Vec3::from);
            Bounds::from_extents([lo + motion.lo, hi + motion.hi])
        };
        let fits = |scale: f32, error: f32| {
            let projected = (error + deformation) * scale;
            projected.is_finite() && projected <= pixels
        };
        let mut i = 0;
        while let Some(branch) = self.branches.get(i) {
            i += 1;
            let pages = &self.ids[branch.pages.clone()];
            if branch.end == i {
                for &id in pages {
                    if !open[id] {
                        let page = &nodes[id];
                        open[id] = moved(page.bounds)
                            .projected_scale(clip, size)
                            .is_none_or(|scale| !fits(scale, page.error));
                    }
                }
            } else {
                let bounds = moved(branch.bounds);
                match bounds.projected_scale(clip, size) {
                    None => {
                        for &id in pages {
                            open[id] = true;
                        }
                    }
                    Some(scale) if fits(scale, branch.error) && bounds.inside(clip) => {}
                    Some(_) => continue,
                }
                i = branch.end;
            }
        }
    }
}

fn build(nodes: &[Node], ids: &mut [usize], base: usize, width: usize, out: &mut Vec<Branch>) {
    let index = out.len();
    let mut bounds = nodes[ids[0]].bounds;
    let mut error = 0f32;
    for &id in ids.iter() {
        bounds = bounds.union(nodes[id].bounds);
        error = error.max(nodes[id].error);
    }
    out.push(Branch {
        bounds,
        error,
        pages: base..base + ids.len(),
        end: 0,
    });
    if ids.len() > width {
        let [lo, hi] = bounds.extents().map(Vec3::from);
        let extent = hi - lo;
        let axis = if extent.x >= extent.y && extent.x >= extent.z {
            0
        } else if extent.y >= extent.z {
            1
        } else {
            2
        };
        ids.sort_unstable_by(|&a, &b| {
            let center = |i: usize| {
                let [lo, hi] = nodes[i].bounds.extents();
                f32::midpoint(lo[axis], hi[axis])
            };
            center(a).total_cmp(&center(b)).then(a.cmp(&b))
        });
        let size = ids.len().div_ceil(width);
        for (i, chunk) in ids.chunks_mut(size).enumerate() {
            build(nodes, chunk, base + i * size, width, out);
        }
    }
    out[index].end = out.len();
}

#[test]
fn mega_geometry_width_preserves_projection_and_offscreen_occluders() {
    let nodes: Vec<_> = (0..131)
        .map(|i| {
            let p = Vec3::new((i as f32 - 70.) * 0.035, 0., 0.5);
            Node {
                bounds: Bounds::from_extents([p, p + Vec3::splat(0.02)]),
                error: 0.0001 * (i % 17) as f32,
                parents: usize::from(i % 9 != 0),
                indices: Vec::new(),
                clusters: Vec::new(),
            }
        })
        .collect();
    let mut counts = Vec::new();
    for width in [2, 8, 16, 64] {
        let tree = Tree::build(&nodes, width);
        counts.push(tree.branches.len());
        for clip in [
            Mat4::IDENTITY,
            Mat4::from_translation(Vec3::X * 6.),
            Mat4::from_scale(Vec3::new(0.1, 1., 1.)),
        ] {
            for pixels in [0., 0.5, 1., 20.] {
                for motion in [
                    Motion::default(),
                    Motion {
                        lo: -0.002 * Vec3::X,
                        hi: 0.003 * Vec3::Y,
                    },
                ] {
                    let mut open: Vec<_> = (0..nodes.len()).map(|i| i % 7 == 0).collect();
                    let mut expected = open.clone();
                    for (id, node) in nodes.iter().enumerate().filter(|(_, n)| n.parents != 0) {
                        let [lo, hi] = node.bounds.extents().map(Vec3::from);
                        let bounds = Bounds::from_extents([lo + motion.lo, hi + motion.hi]);
                        expected[id] |=
                            bounds
                                .projected_scale(clip, [1920, 1080])
                                .is_none_or(|scale| {
                                    let value =
                                        (node.error + (motion.hi - motion.lo).length()) * scale;
                                    !value.is_finite() || value > pixels
                                });
                    }
                    tree.refine(&nodes, clip, [1920, 1080], pixels, motion, &mut open);
                    assert_eq!(open, expected);
                }
            }
        }
    }
    assert_ne!(counts[0], counts[1]);
}
