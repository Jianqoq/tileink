//! When a camera crosses a pose threshold, retarget a placement to an
//! already bound BLAS without recompiling the scene or resetting history.
use super::{QueryCache, QueryView, Result, invalid};
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::native::scene3d) struct PoseSlot {
    index: usize,
    uv: u32,
    pub(in crate::native::scene3d) width: usize,
}

impl QueryView {
    pub(in crate::native::scene3d) fn pose_slot(&self, row: usize, id: u64) -> Option<PoseSlot> {
        if !self.linear
            || self.map.partition.is_some()
            || self.motion.is_some()
            || self.endpoints != 0
        {
            return None;
        }
        let key = self.keys.get(row)?;
        let input = &self.inputs[key.slot];
        let width = self.map.groups.as_ref().map_or(1, |g| g.widths[key.slot]);
        if key.id != id
            || key.anchor.is_some()
            || key.alpha != 0
            || input.pose.is_none()
            || input.clustered
            || (input.lod.is_none() && width == 1)
        {
            return None;
        }
        Some(PoseSlot {
            index: key.slot,
            uv: key.uv_pattern,
            width,
        })
    }

    pub(super) fn same_pose(&self, from: usize, to: usize) -> bool {
        let a = &self.inputs[from];
        let b = &self.inputs[to];
        a.vertices == b.vertices
            && a.stride == b.stride
            && a.pose
                .as_ref()
                .zip(b.pose.as_ref())
                .is_some_and(|(p, q)| Rc::ptr_eq(&p.source, &q.source))
            && match (&a.lod, &b.lod) {
                (Some(p), Some(q)) => Rc::ptr_eq(&p.origin, &q.origin),
                // Exact siblings are duplicated only as physical BLAS members.
                (None, None) => Rc::ptr_eq(&a.geometry, &b.geometry),
                _ => false,
            }
    }
}

impl QueryCache {
    pub(in crate::native::scene3d) fn redirect_poses(
        &mut self,
        changes: &[(usize, PoseSlot)],
    ) -> Result<&QueryView> {
        if changes.is_empty() {
            return self.fixed_poses();
        }
        let v = self
            .view
            .as_mut()
            .filter(|v| v.batch_poses(self.policy) && v.motion.is_none())
            .ok_or_else(|| invalid("pose levels need a completed fixed scene"))?;
        self.edits.clear();
        let mut last = None;
        for &(row, slot) in changes {
            let Some(&key) = v.keys.get(row) else {
                return Err(invalid("missing pose placement"));
            };
            if slot.index >= v.inputs.len()
                || !v.same_pose(key.slot, slot.index)
                || last.is_some_and(|prev| prev >= row)
            {
                return Err(invalid("invalid pose level remap"));
            }
            last = Some(row);
            self.edits.push((
                row,
                super::cache::InstanceKey {
                    slot: slot.index,
                    uv_pattern: slot.uv,
                    ..key
                },
            ));
        }
        v.patch(&self.device, &self.edits, self.policy)?;
        v.stats.checked_instances = changes.len();
        Ok(v)
    }
}
