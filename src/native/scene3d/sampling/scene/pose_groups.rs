//! A repeated object may be split into one posed mesh per material. Keep
//! those identities in the scene table, but traverse a single instance BVH.
#[cfg(any(feature = "dx12", feature = "vulkan"))]
pub(super) mod overlap;
use super::cache::InstanceKey;
use crate::native::runtime::ray::{Build, PoseGroups};
use std::rc::Rc;

impl PoseGroups {
    // Negative one-based addresses share the virtual-page encoding.
    // Compound runs cannot contain pages or endpoint proposals.
    pub(super) fn motion_alias(&self, index: usize) -> f32 {
        -((self.records[index] + 1) as f32)
    }
}

pub(super) fn plan(build: &Build, keys: &[InstanceKey]) -> Option<Rc<PoseGroups>> {
    if build.partition.is_some() || build.meshes.len() < 2 || build.reuse.is_some() {
        return None;
    }
    let triangles = build
        .meshes
        .iter()
        .map(|m| {
            let eligible = m.pose.is_some() && !m.clustered && m.cached.is_none();
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            let eligible = eligible && m.pose.as_ref().is_some_and(|p| p.cutout.is_none());
            if eligible { m.indices / 3 } else { 0 }
        })
        .collect::<Vec<_>>();
    runs(&triangles, keys).map(Rc::new)
}

fn runs(triangles: &[u32], keys: &[InstanceKey]) -> Option<PoseGroups> {
    // Verify every occurrence. Equal numbers of A and B plus a B after
    // every A proves a bijection, including when objects are interleaved.
    let mut copies = vec![0; triangles.len()];
    let mut paired = vec![true; triangles.len()];
    for (index, key) in keys.iter().enumerate() {
        if key.alpha != 0 || key.policy.endpoints || key.anchor.is_some() {
            return None;
        }
        copies[key.slot] += 1;
        paired[key.slot] &= keys.get(index + 1).is_some_and(|b| {
            b.slot == key.slot + 1 && b.model == key.model && b.policy == key.policy
        });
    }
    let mut widths = vec![1; triangles.len()];
    let mut start = 0;
    let mut merged = false;
    while start < widths.len() {
        let mut end = start;
        let mut total = triangles[start];
        // Keep the existing per-mesh triangle bound for a combined build.
        while total > 0
            && copies[start] > 1
            && end + 1 < widths.len()
            && paired[end]
            && copies[start] == copies[end + 1]
            && triangles[end + 1] != 0
            && u64::from(total) + u64::from(triangles[end + 1]) <= super::EXACT as u64
        {
            end += 1;
            total += triangles[end];
            widths[end] = 0;
            merged = true;
        }
        widths[start] = end + 1 - start;
        start = end + 1;
    }
    if !merged {
        return None;
    }
    let mut count = 0;
    let records = keys
        .iter()
        .map(|key| {
            count += usize::from(widths[key.slot] != 0);
            (count - 1) as u32
        })
        .collect();
    Some(PoseGroups {
        widths: widths.into_boxed_slice(),
        records,
        count,
    })
}

/// Posed vertices can change independently. A change of transform or mask
/// must keep the complete set of siblings coincident. Edits are sorted.
pub(super) fn compatible(
    groups: &PoseGroups,
    keys: &[InstanceKey],
    edits: &[(usize, InstanceKey)],
) -> bool {
    edits.iter().enumerate().all(|(at, &(index, key))| {
        let old = keys[index];
        if old.model == key.model && old.policy == key.policy {
            return true;
        }
        let same = |e: &(usize, InstanceKey), i: usize| {
            e.0 == i && e.1.model == key.model && e.1.policy == key.policy
        };
        let id = groups.records[index];
        (index == 0
            || groups.records[index - 1] != id
            || (at > 0 && same(&edits[at - 1], index - 1)))
            && (groups.records.get(index + 1) != Some(&id)
                || edits.get(at + 1).is_some_and(|e| same(e, index + 1)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::{Mat4, Vec3};

    fn keys() -> [InstanceKey; 6] {
        std::array::from_fn(|i| InstanceKey {
            id: i as u64,
            slot: i % 3,
            policy: Default::default(),
            model: Mat4::from_translation(Vec3::X * (i / 3) as f32),
            limit: 0,
            anchor: None,
            alpha: 0,
            uv_pattern: 0,
            material: i,
        })
    }

    #[test]
    fn repeated_runs_require_a_bijection_and_equal_transforms() {
        let mut keys = keys();
        let g = runs(&[1; 3], &keys).unwrap();
        assert_eq!(&*g.widths, &[3, 0, 0]);
        assert_eq!(&*g.records, &[0, 0, 0, 1, 1, 1]);
        assert_eq!(g.count, 2);
        assert!(runs(&[1; 3], &keys[..3]).is_none());
        // The middle draw is rigid, or belongs to a separate layout.
        assert!(runs(&[1, 0, 1], &keys).is_none());
        assert!(runs(&[1, super::super::EXACT as u32, 1], &keys).is_none());
        // The missing trailing copy must stay independent.
        let tail = runs(&[1; 3], &keys[..5]).unwrap();
        assert_eq!(&*tail.widths, &[2, 0, 1]);
        keys[4].model = Mat4::IDENTITY;
        assert!(runs(&[1; 3], &keys).is_none());
        keys[4].model = keys[3].model;
        keys[4].policy.mask = 1;
        assert!(runs(&[1; 3], &keys).is_none());
        keys[4].policy.mask = 255;
        keys[4].alpha = 1;
        assert!(runs(&[1; 3], &keys).is_none());
    }

    #[test]
    fn sparse_edits_check_both_sides_of_each_changed_group() {
        let keys = keys();
        let g = runs(&[1; 3], &keys).unwrap();
        let mut moved = [3, 4, 5].map(|i| {
            (
                i,
                InstanceKey {
                    model: Mat4::IDENTITY,
                    ..keys[i]
                },
            )
        });
        assert!(compatible(&g, &keys, &[]));
        assert!(compatible(&g, &keys, &moved));
        assert!(!compatible(&g, &keys, &moved[1..]));
        assert!(!compatible(&g, &keys, &moved[..2]));
        assert!(!compatible(&g, &keys, &[moved[0], moved[2]]));
        moved[1].1.model = keys[4].model;
        assert!(!compatible(&g, &keys, &moved));
        moved[1].1.material = 99;
        assert!(compatible(&g, &keys, &[moved[1]]));
    }
}
