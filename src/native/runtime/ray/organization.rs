//! A physical layout for ordinary DXR triangle geometry. Logical objects and
//! triangles keep their original IDs, including across splits and edits.
use glam::{Mat4, Vec3};
use std::{ops::Range, rc::Rc};

/// A DXR instance ID with this bit set addresses a range of geometry hits.
pub(in crate::native) const REMAPPED: u32 = 1 << 23;
const MAX_PARTS: usize = 32;
const SPLIT_DEPTH: u8 = 3;

#[derive(Clone, Copy, Debug)]
pub(in crate::native) struct Bounds(pub [Vec3; 2]);

impl Bounds {
    fn union(self, other: Self) -> Self {
        Self([self.0[0].min(other.0[0]), self.0[1].max(other.0[1])])
    }

    fn area(self) -> f32 {
        let d = (self.0[1] - self.0[0]).max(Vec3::ZERO);
        d.x * d.y + d.x * d.z + d.y * d.z
    }

    fn overlap(self, other: Self) -> f32 {
        let bounds = Self([self.0[0].max(other.0[0]), self.0[1].min(other.0[1])]);
        if bounds.0[0].cmple(bounds.0[1]).all() {
            bounds.area()
        } else {
            0.
        }
    }

    fn world(self, model: Mat4) -> Self {
        let [low, high] = self.0;
        let mut a = model.w_axis.truncate();
        let mut b = a;
        for (i, axis) in [model.x_axis, model.y_axis, model.z_axis]
            .into_iter()
            .enumerate()
        {
            let x = axis.truncate() * low[i];
            let y = axis.truncate() * high[i];
            a += x.min(y);
            b += x.max(y);
        }
        Self([a, b])
    }
}

#[derive(Clone, Debug)]
pub(in crate::native) struct Cut {
    pub triangles: Range<u32>,
    pub bounds: Bounds,
}

/// Consider cuts in the immutable index buffer. A contiguous range needs
/// neither copied indices nor a per-triangle remap. Test the projected area
/// of both children against the source, with headroom for a second TLAS
/// leaf. This is a layout heuristic inspired by the SAH, not a BVH builder.
/// PBRT 4e, Pharr, Jakob and Humphreys, §7.3.
pub(in crate::native) fn split(
    indices: &[u32],
    mut position: impl FnMut(u32) -> Vec3,
) -> Option<Box<[Cut]>> {
    const MIN_TRIANGLES: usize = 2;
    let triangles = indices.as_chunks::<3>().0;
    if triangles.len() < 2 * MIN_TRIANGLES {
        return None;
    }
    let block = if triangles.len() <= 64 {
        MIN_TRIANGLES
    } else {
        16
    };
    let bounds: Vec<_> = triangles
        .chunks(block)
        .map(|faces| {
            let origin = position(faces[0][0]);
            faces
                .iter()
                .flatten()
                .skip(1)
                .map(|&i| position(i))
                .fold(Bounds([origin; 2]), |b, p| b.union(Bounds([p; 2])))
        })
        .collect();
    let mut cuts = Vec::new();
    let mut suffix = vec![bounds[0]; bounds.len()];
    split_ranges(
        &bounds,
        &mut suffix,
        SPLIT_DEPTH,
        0,
        block as u32,
        triangles.len() as u32,
        &mut cuts,
    );
    (cuts.len() > 1).then(|| cuts.into_boxed_slice())
}

fn split_ranges(
    bounds: &[Bounds],
    suffix: &mut [Bounds],
    remaining: u8,
    first: u32,
    block: u32,
    end: u32,
    out: &mut Vec<Cut>,
) {
    let mut total = bounds[bounds.len() - 1];
    for (b, s) in bounds.iter().zip(suffix.iter_mut()).rev() {
        total = total.union(*b);
        *s = total;
    }
    let mut best = 0;
    if remaining > 0 {
        let mut best_cost = total.area() * 0.7;
        let mut left = bounds[0];
        for (i, (&b, right)) in bounds.iter().zip(suffix.iter().skip(1)).enumerate() {
            left = left.union(b);
            let cost = left.area() + right.area();
            if cost < best_cost {
                best_cost = cost;
                best = i + 1;
            }
        }
    }
    if best == 0 {
        out.push(Cut {
            triangles: first..end,
            bounds: total,
        });
        return;
    }
    let middle = first + best as u32 * block;
    let (left, right) = suffix.split_at_mut(best);
    split_ranges(
        &bounds[..best],
        left,
        remaining - 1,
        first,
        block,
        middle,
        out,
    );
    split_ranges(
        &bounds[best..],
        right,
        remaining - 1,
        middle,
        block,
        end,
        out,
    );
}

#[derive(Clone, Copy)]
pub(in crate::native) struct Object<'a> {
    pub slot: usize,
    pub mesh: usize,
    pub mask: u8,
    pub model: Mat4,
    pub bounds: Bounds,
    pub triangles: u32,
    pub cuts: Option<&'a [Cut]>,
}

#[derive(Clone, Debug)]
pub(in crate::native) struct Part {
    pub slot: usize,
    pub mesh: usize,
    pub model: Mat4,
    pub triangles: Range<u32>,
}

pub(in crate::native) struct Group {
    pub mask: u8,
    pub parts: Box<[Part]>,
}

impl Group {
    /// Keep the original instance transform for co-transformed data.
    /// Otherwise use a nearby translation as the common BLAS space.
    pub fn model(&self) -> Mat4 {
        let first = self.parts[0].model;
        if self.parts.iter().all(|p| p.model == first) {
            first
        } else {
            Mat4::from_translation(first.w_axis.truncate())
        }
    }
}

#[derive(Clone)]
pub(in crate::native) struct Layout {
    pub groups: Rc<[Group]>,
    pub owned: Rc<[bool]>,
    pub models: Box<[Mat4]>,
}

impl Layout {
    // In remapped instance IDs, the low bits index an 8-byte record in
    // the packed object buffer. The shader needs only one dependent read.
    pub fn fits(&self, capacity: usize) -> bool {
        2 + 10 * capacity + self.hits().count() <= REMAPPED as usize
    }

    pub fn hits(&self) -> impl Iterator<Item = [u32; 2]> + '_ {
        self.groups
            .iter()
            .flat_map(|g| g.parts.iter().map(|p| [p.slot as u32, p.triangles.start]))
    }

    pub fn count(&self) -> usize {
        self.groups.len() + self.owned.iter().filter(|&&owned| !owned).count()
    }
}

struct Item {
    bounds: Bounds,
    part: Part,
    split: bool,
}

/// Preserving instance sharing is handled by the caller through mesh
/// eligibility. Only equally masked placements can share a DXR instance.
/// Juha Sjoholm, NVIDIA, "Creating Optimal Meshes for Ray Tracing" (2020).
pub(in crate::native) fn plan<'a>(
    models: Box<[Mat4]>,
    objects: impl Iterator<Item = Object<'a>>,
) -> Option<Layout> {
    if models.len() >= REMAPPED as usize {
        return None;
    }
    let mut masked = std::collections::BTreeMap::<u8, Vec<Item>>::new();
    for o in objects {
        if !o.bounds.world(o.model).area().is_finite() {
            continue;
        }
        let mut insert = |cut: Cut, split| {
            let bounds = cut.bounds.world(o.model);
            masked.entry(o.mask).or_default().push(Item {
                bounds,
                part: Part {
                    slot: o.slot,
                    mesh: o.mesh,
                    model: o.model,
                    triangles: cut.triangles,
                },
                split,
            });
        };
        if let Some(cuts) = o.cuts {
            for cut in cuts {
                insert(cut.clone(), true);
            }
        } else {
            insert(
                Cut {
                    triangles: 0..o.triangles,
                    bounds: o.bounds,
                },
                false,
            );
        }
    }
    let mut groups = Vec::new();
    let mut owned = vec![false; models.len()].into_boxed_slice();
    for (mask, mut items) in masked {
        cluster(&mut items, &mut |items| {
            if items.len() > 1 || items[0].split {
                for item in items {
                    owned[item.part.slot] = true;
                }
                groups.push(Group {
                    mask,
                    parts: items.iter().map(|item| item.part.clone()).collect(),
                });
            }
        });
    }
    let layout = Layout {
        groups: groups.into(),
        owned: owned.into(),
        models,
    };
    (!layout.groups.is_empty()
        && layout.count() <= 0x100_0000
        && layout.hits().count() <= REMAPPED as usize)
        .then_some(layout)
}

fn cluster(items: &mut [Item], emit: &mut impl FnMut(&[Item])) {
    let Some((first, rest)) = items.split_first() else {
        return;
    };
    let joined = rest
        .iter()
        .fold(first.bounds, |b, item| b.union(item.bounds));
    if items.len() == 1 || can_merge(items, joined) {
        emit(items);
        return;
    }
    let range = joined.0[1] - joined.0[0];
    let axis = range.max_position();
    let center = |i: &Item| i.bounds.0[0][axis] * 0.5 + i.bounds.0[1][axis] * 0.5;
    items.sort_unstable_by(|a, b| {
        center(a)
            .total_cmp(&center(b))
            .then(a.part.slot.cmp(&b.part.slot))
            .then(a.part.triangles.start.cmp(&b.part.triangles.start))
    });
    let guard = (items.len() / 4).max(1);
    let middle = (guard..=items.len() - guard)
        .map(|i| (i, center(&items[i]) - center(&items[i - 1])))
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .filter(|(_, gap)| *gap > 0.)
        .map_or(items.len() / 2, |(i, _)| i);
    let (left, right) = items.split_at_mut(middle);
    cluster(left, emit);
    cluster(right, emit);
}

fn can_merge(items: &[Item], joined: Bounds) -> bool {
    if items.len() > MAX_PARTS {
        return false;
    }
    // Compare each part to the largest part, so a chain of weak overlaps
    // cannot grow into one TLAS instance spanning the entire level.
    let Some(largest) = items
        .iter()
        .map(|item| item.bounds)
        .max_by(|a, b| a.area().total_cmp(&b.area()))
    else {
        return false;
    };
    joined.area() <= largest.area() * 1.5
        && items.iter().all(|i| {
            let area = i.bounds.area();
            area > 0. && largest.overlap(i.bounds) >= 0.5 * area
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loose_index_ranges_keep_every_original_triangle() {
        let points = [
            Vec3::ZERO,
            Vec3::X,
            Vec3::Y,
            Vec3::Z * 50.,
            Vec3::X + Vec3::Z * 50.,
            Vec3::Y + Vec3::Z * 50.,
        ];
        let ids = [0, 1, 2, 0, 2, 1, 3, 4, 5, 3, 5, 4];
        let cuts = split(&ids, |i| points[i as usize]).unwrap();
        assert_eq!(
            cuts.iter().map(|c| c.triangles.clone()).collect::<Vec<_>>(),
            [0..2, 2..4]
        );
        assert!(split(&[0, 1, 2].repeat(20), |i| points[i as usize]).is_none());
    }

    #[test]
    fn merge_overlapping_parts_across_placements_and_keep_disjoint_parts() {
        let models = [0., 0.2, 20., 0.].map(|x| Mat4::from_translation(Vec3::X * x));
        let objects = models.iter().enumerate().map(|(slot, &model)| Object {
            slot,
            mesh: slot,
            mask: if slot == 3 { 1 } else { 2 },
            model,
            bounds: Bounds([Vec3::ZERO, Vec3::ONE]),
            triangles: 12,
            cuts: None,
        });
        let layout = plan(Box::new(models), objects).unwrap();
        assert_eq!(layout.count(), 3);
        assert_eq!(&*layout.owned, &[true, true, false, false]);
        assert_eq!(layout.hits().collect::<Vec<_>>(), [[0, 0], [1, 0]]);
    }
}
