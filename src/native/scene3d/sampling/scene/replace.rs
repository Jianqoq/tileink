//! Sparse replacement of rigid mesh slots in an otherwise resident scene.
use super::super::super::{Geometry, Mesh, Vertex};
use super::{EXACT, QueryCache, Result, invalid};
use std::rc::Rc;

impl QueryCache {
    pub(in crate::native::scene3d) fn replace_meshes(
        &mut self,
        changes: &[(usize, &Mesh)],
    ) -> Result<()> {
        let v = self
            .view
            .as_mut()
            .filter(|v| {
                v.map.built.get()
                    && v.map.partition.is_none()
                    && v.motion.is_none()
                    && v.endpoints == 0
                    && v.pages.is_empty()
                    && (v.batch_poses(self.policy) || v.inputs.iter().all(|m| m.pose.is_none()))
            })
            .ok_or_else(|| invalid("mesh replacement requires a submitted fixed layout"))?;

        let device = &self.device;
        let mut replacements = Vec::with_capacity(changes.len());
        self.edits.clear();
        // Sort only the dirty rows, never the full placement table. Reject
        // duplicate rows even if one of the edits would have been a no-op.
        let mut edits = changes.to_vec();
        edits.sort_unstable_by_key(|&(i, _)| i);
        let mut last = None;
        for (ordinal, mesh) in edits {
            if last == Some(ordinal) {
                return Err(invalid("duplicate mesh placement"));
            }
            last = Some(ordinal);
            let row = v
                .slot(ordinal)
                .filter(|&i| i < v.keys.len())
                .ok_or_else(|| invalid("unknown mesh placement"))?;
            let mut key = v.keys[row];
            let slot = key.slot;
            let old = &v.inputs[slot];
            if v.references[slot] != 1
                || key.alpha != 0
                || key.anchor.is_some()
                || old.pose.is_some()
                || old.clustered
                || old.stride as usize != size_of::<Vertex>()
                || v.map.groups.as_ref().is_some_and(|g| g.widths[slot] != 1)
            {
                return Err(invalid(
                    "cannot replace a shared, posed or nonstandard mesh slot",
                ));
            }
            let Geometry::Fixed(geometry) = &mesh.geometry else {
                return Err(invalid("a replacement must have fixed geometry"));
            };
            if !device.context.shares_device(&mesh.context)
                || mesh.extended
                || mesh.usable_faces == 0
                || mesh.count as usize / 3 > EXACT
            {
                return Err(invalid("invalid replacement geometry"));
            }
            if Rc::ptr_eq(&old.geometry, geometry) {
                continue;
            }
            let mut next = old.clone();
            next.geometry = Rc::clone(geometry);
            next.vertices = mesh.vertices as u32;
            next.indices = mesh.count;
            next.primitive_id = mesh.primitive_id;
            next.cluster_width = mesh.cluster_width;
            next.ray_partition.clone_from(&mesh.ray_partition);
            next.lod.clone_from(&mesh.lod);
            next.previous = None;
            next.cached = device.geometry.borrow_mut().get(mesh, geometry, false);
            replacements.push((slot, next));
            key.uv_pattern = mesh.uv_pattern;
            self.edits.push((row, key));
        }
        self.edits.sort_unstable_by_key(|&(i, _)| i);
        v.update_rows(
            device,
            &self.edits,
            self.policy,
            v.keys.len(),
            &replacements,
        )?;
        v.stats.checked_instances = changes.len();
        Ok(())
    }
}
