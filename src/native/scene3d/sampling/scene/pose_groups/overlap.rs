//! Keep overlapping material packets together when a repeated object uses
//! multiple index cuts. This is a layout decision only, never a visibility
//! test. Every selected triangle is still in the acceleration structure.
use super::super::{EXACT, slots::Record};
use crate::native::{
    runtime::pose::Storage,
    scene3d::{Mesh, visibility::Bounds},
};
use glam::{Vec3, Vec3Swizzles};
use rustc_hash::FxHashMap;
use std::{ptr, rc::Rc};

struct Cut {
    // The first occurrence gives this cut a unique key across all streams.
    anchor: usize,
    copies: usize,
}

struct Family {
    first: usize,
    prefix: usize,
    cuts: FxHashMap<*const Mesh, Cut>,
    smallest: usize,
    largest: usize,
}

// Use box surface area rather than volume so planar sheets also qualify.
// Only pay to duplicate a BLAS member if most of both boxes overlap.
fn overlaps(a: Bounds, b: Bounds) -> bool {
    let [lo, hi] = a.extents().map(Vec3::from);
    let [min, max] = b.extents().map(Vec3::from);
    let intersection = hi.min(max) - lo.max(min);
    let area = |v: Vec3| v.dot(v.yzx());
    let larger = area(hi - lo).max(area(max - min));
    larger.is_finite()
        && larger > 0.
        && intersection.min_element() >= 0.
        && area(intersection) * 2. >= larger
}

type Row<'a> = (usize, Record<'a>);

// Walk only the adjacent invariant suffix. It must be identical on every
// placement, including mask, stream and relative order.
fn siblings<'a>(
    rows: &[Row<'a>],
    index: usize,
) -> impl Iterator<Item = (&'a Mesh, *const Storage)> {
    let (_, ((_, _, model, _), _, policy)) = rows[index];
    rows[..index]
        .iter()
        .rev()
        .map_while(move |(_, ((_, g, m, _), mesh, p))| {
            if *m != model || *p != policy || mesh.lod.is_some() {
                return None;
            }
            Some((*mesh, Rc::as_ptr(&g.stream?.storage)))
        })
}

pub(in super::super) fn anchors(rows: &[Row<'_>]) -> Vec<usize> {
    let mut families = FxHashMap::default();
    for (index, (_, ((_, chain, _, _), mesh, policy))) in rows.iter().enumerate() {
        if policy.endpoints || chain.motion_anchor.is_some() {
            return Vec::new();
        }
        let (Some(lod), Some(stream)) = (&mesh.lod, chain.stream) else {
            continue;
        };
        let family = families
            .entry((Rc::as_ptr(&lod.origin), Rc::as_ptr(&stream.storage)))
            .or_insert_with(|| Family {
                first: index,
                smallest: usize::MAX,
                largest: 0,
                prefix: siblings(rows, index).count(),
                cuts: FxHashMap::default(),
            });
        if family.prefix != 0 {
            let cut = family.cuts.entry(ptr::from_ref(*mesh)).or_insert(Cut {
                anchor: index + 1,
                copies: 0,
            });
            cut.copies += 1;
            family.prefix = siblings(rows, family.first)
                .zip(siblings(rows, index))
                .take(family.prefix)
                .take_while(|((a, s), (b, t))| {
                    ptr::eq(*a, *b) && s == t && (cut.copies > 1 || overlaps(a.bounds, mesh.bounds))
                })
                .count();
            let triangles = (mesh.count / 3) as usize;
            family.smallest = family.smallest.min(triangles);
            family.largest = family.largest.max(triangles);
        }
    }
    families.retain(|_, family| {
        if family.prefix == 0
            || family.cuts.len() < 2
            || family.cuts.values().any(|cut| cut.copies < 2)
        {
            return false;
        }
        // The extra BLAS members together may cost at most the smallest
        // active cut. Vertices and history stay shared even when slots differ.
        let limit = family.smallest / (family.cuts.len() - 1);
        let mut remaining = limit.min(EXACT.saturating_sub(family.largest));
        family.prefix = siblings(rows, family.first)
            .take(family.prefix)
            .take_while(|(mesh, _)| {
                let Some(rest) = remaining.checked_sub((mesh.count / 3) as usize) else {
                    return false;
                };
                remaining = rest;
                true
            })
            .count();
        family.prefix != 0
    });
    if families.is_empty() {
        return Vec::new();
    }
    let mut anchors = vec![0; rows.len()];
    for (i, (_, ((_, chain, _, _), mesh, _))) in rows.iter().enumerate() {
        if let (Some(lod), Some(stream)) = (&mesh.lod, chain.stream)
            && let Some(family) =
                families.get(&(Rc::as_ptr(&lod.origin), Rc::as_ptr(&stream.storage)))
        {
            anchors[i - family.prefix..i].fill(family.cuts[&ptr::from_ref(*mesh)].anchor);
        }
    }
    anchors
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distinguishes_overlapping_sheets_from_small_or_separate_parts() {
        let sheet = Bounds::from_extents([Vec3::ZERO, Vec3::new(1., 1., 0.)]);
        let offset = Bounds::from_extents([Vec3::new(0.1, 0., 0.), Vec3::new(1.1, 1., 0.)]);
        let small = Bounds::from_extents([Vec3::ZERO, Vec3::new(0.2, 0.2, 0.)]);
        let behind = Bounds::from_extents([Vec3::Z, Vec3::ONE]);
        assert!(overlaps(sheet, offset));
        assert!(!overlaps(sheet, small));
        assert!(!overlaps(behind, sheet));
        assert!(!overlaps(sheet, Bounds::from_extents([Vec3::ZERO; 2])));
    }
}
