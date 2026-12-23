//! Reuse cuts already present in the current ray scene. A placement is a
//! run of material packets with one transform and motion envelope. Store
//! their breakpoints once. Cold cuts still require a regular submission.
use super::{FxHashMap, PoseView, Scene, Vec3, View, supported};
use crate::native::scene3d::{
    Mat4,
    pbr::Instance,
    sampling::scene::{PoseSlot, QueryView},
};
use rayon::prelude::*;
use std::cell::RefCell;

struct Cut {
    error: f32,
    simplified: usize,
    slots: Vec<PoseSlot>,
}
struct Template {
    bounds: [Vec3; 2],
    cuts: Vec<Cut>,
}
struct Placement {
    transform: Mat4,
    row: usize,
    template: usize,
    current: usize,
}

fn envelope(instance: &Instance<'_>, scene: &Scene<'_>) -> Option<[Vec3; 2]> {
    let chain = instance.geometry;
    chain.original.pose_levels.as_ref()?;
    if !supported(scene.materials.get(instance.material)?) {
        return None;
    }
    chain.stream?.bounds.get()
}

impl Template {
    fn new(instances: &[Instance<'_>], bounds: [Vec3; 2]) -> Option<Self> {
        let sets = instances
            .iter()
            .map(|i| i.geometry.original.pose_levels.as_deref())
            .collect::<Option<Vec<_>>>()?;
        let mut limits = vec![0f32];
        for set in &sets {
            limits[0] = limits[0].max(set.floor);
            limits.extend(set.levels.iter().map(|v| v.0));
        }
        let floor = limits[0];
        limits.retain(|&e| e >= floor);
        limits.sort_unstable_by(f32::total_cmp);
        limits.dedup();
        let cuts = limits
            .into_iter()
            .map(|error| {
                let simplified = sets
                    .iter()
                    .filter(|s| s.floor > 0. || s.levels.first().is_some_and(|l| l.0 <= error))
                    .count();
                Cut {
                    error,
                    simplified,
                    slots: Vec::new(),
                }
            })
            .collect();
        Some(Self { bounds, cuts })
    }
    fn level(&self, projection: PoseView, model: Mat4) -> Option<usize> {
        let budget = projection.allowance(model, self.bounds);
        self.cuts
            .partition_point(|c| c.error <= budget)
            .checked_sub(1)
    }
}

// One projection per placement, not per leaf packet. The candidate list
// contains no scene references and can be evaluated in parallel. A probe
// never changes the last submitted choice.
pub(super) struct Travel {
    templates: Vec<Template>,
    placements: Vec<Placement>,
    size: [u32; 2],
    tolerance: f32,
    pending: RefCell<(Option<View>, Vec<usize>)>,
}

pub(super) fn same_view(a: View, b: View) -> bool {
    a.camera == b.camera
        && a.vertical_fov.to_bits() == b.vertical_fov.to_bits()
        && a.near.to_bits() == b.near.to_bits()
        && a.far.to_bits() == b.far.to_bits()
}

impl Travel {
    pub(super) fn capture(
        scene: &Scene<'_>,
        view: View,
        size: [u32; 2],
        query: &QueryView,
    ) -> Option<Self> {
        let tolerance = scene.max_error_pixels;
        let projection = PoseView::new(view, size, tolerance).ok()?;
        let mut lookup = FxHashMap::default();
        let mut templates = Vec::<Template>::new();
        let mut placements = Vec::new();
        let mut row = 0;
        let mut key = Vec::new();
        let mut slots = Vec::new();
        while row < scene.instances.len() {
            let first = &scene.instances[row];
            let Some(bounds) = envelope(first, scene) else {
                row += 1;
                continue;
            };
            let transform = first.model;
            // A variable cut can share a compound BLAS with invariant
            // siblings immediately before it. Redirect the whole record,
            // but only the variable packets participate in projection.
            let first_lod = row;
            let mut slot = query.pose_slot(row, first.motion_id)?;
            while slot.width == 0 {
                let sibling = &scene.instances[row.checked_sub(1)?];
                if sibling.model != transform || sibling.geometry.original.pose_levels.is_some() {
                    // A separate motion envelope must keep its own selection.
                    // complete_remap will reject changes to a partial compound.
                    break;
                }
                row -= 1;
                slot = query.pose_slot(row, sibling.motion_id)?;
            }
            key.clear();
            slots.clear();
            for (offset, i) in scene.instances[row..].iter().enumerate() {
                if row + offset > first_lod
                    && (i.model != transform || envelope(i, scene) != Some(bounds))
                {
                    break;
                }
                let g = i.geometry;
                key.push((
                    std::ptr::from_ref(g.original),
                    std::ptr::from_ref(g.stream?),
                ));
                slots.push(query.pose_slot(row + offset, i.motion_id)?);
            }
            let end = row + slots.len();
            let template = if let Some(&id) = lookup.get(&key) {
                id
            } else {
                let id = templates.len();
                templates.push(Template::new(&scene.instances[first_lod..end], bounds)?);
                lookup.insert(key.clone(), id);
                id
            };
            let t = &mut templates[template];
            let current = t.level(projection, transform)?;
            let cut = &mut t.cuts[current];
            if cut.slots.is_empty() {
                cut.slots.clone_from(&slots);
            } else if cut.slots != slots {
                return None;
            }
            placements.push(Placement {
                transform,
                row,
                template,
                current,
            });
            row = end;
        }
        if placements.is_empty() {
            return None;
        }
        let pending = RefCell::new((None, vec![0; placements.len()]));
        Some(Self {
            templates,
            placements,
            size,
            tolerance,
            pending,
        })
    }

    pub(super) fn prepare(&self, view: View) -> bool {
        let mut pending = self.pending.borrow_mut();
        if pending.0.is_some_and(|v| same_view(view, v)) {
            return true;
        }
        pending.0 = None;
        let Ok(projection) = PoseView::new(view, self.size, self.tolerance) else {
            return false;
        };
        let templates = &self.templates;
        let valid = self
            .placements
            .par_iter()
            .zip(pending.1.par_iter_mut())
            .with_min_len(4096)
            .all(|(p, next)| {
                let t = &templates[p.template];
                let Some(level) = t.level(projection, p.transform) else {
                    return false;
                };
                if level != p.current {
                    let before = &t.cuts[p.current].slots;
                    let after = &t.cuts[level].slots;
                    if !complete_remap(
                        before.iter().map(|s| s.width),
                        after.iter().map(|s| s.width),
                    ) {
                        return false;
                    }
                }
                *next = level;
                true
            });
        if valid {
            pending.0 = Some(view);
        }
        valid
    }

    pub(super) fn advance(&mut self, simplified: &mut usize) -> Vec<(usize, PoseSlot)> {
        let mut changes = Vec::new();
        let (_, next) = self.pending.get_mut();
        for (p, &level) in self.placements.iter_mut().zip(next.iter()) {
            if level == p.current {
                continue;
            }
            let t = &self.templates[p.template];
            let old = &t.cuts[p.current];
            let new = &t.cuts[level];
            *simplified = *simplified - old.simplified + new.simplified;
            for (i, (a, b)) in old.slots.iter().zip(&new.slots).enumerate() {
                if a != b {
                    changes.push((p.row + i, *b));
                }
            }
            p.current = level;
        }
        changes
    }
}

// A placement can cover only the tail of a compound BLAS (for example
// foliage sharing a build with a rigidly detailed trunk). This is safe
// until its selected cut actually changes. Require complete, compatible
// groups on both sides before redirecting any slots.
fn complete_remap(
    old: impl ExactSizeIterator<Item = usize>,
    new: impl ExactSizeIterator<Item = usize>,
) -> bool {
    if old.len() == 0 || old.len() != new.len() {
        return false;
    }
    let mut remaining = 0;
    for (a, b) in old.zip(new) {
        if a != b || (remaining == 0) != (a != 0) {
            return false;
        }
        if remaining == 0 {
            remaining = a;
        }
        remaining -= 1;
    }
    remaining == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redirects_only_whole_compound_runs() {
        let accepts =
            |a: &[usize], b: &[usize]| complete_remap(a.iter().copied(), b.iter().copied());
        assert!(accepts(&[2, 0, 1], &[2, 0, 1]));
        assert!(!accepts(&[0], &[0]));
        assert!(!accepts(&[2], &[2]));
        assert!(!accepts(&[2, 0], &[1, 1]));
        assert!(!accepts(&[1], &[]));
    }
}
