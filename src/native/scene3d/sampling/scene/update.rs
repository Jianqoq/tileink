//! Slot edits can reuse a fixed native capacity. Both the native
//! descriptor changes and the matching shader records travel in the same job.
use super::{QueryView, Result, SamplingDevice, cache::InstanceKey, invalid};
use crate::native::runtime::ray::{Acceleration, Build, MeshInput, PoseInput};
use glam::Mat4;

// Changes belong to the unsubmitted snapshot. Keep only the destinations of
// rigid moves. The validated matrices already live in QueryView::keys so a
// cancelled recording can reconstruct the same packet without a second copy.
pub(super) enum Pending {
    None,
    Rows(Vec<(usize, Vec<u8>)>),
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    Transforms(Vec<u32>),
}

#[cfg(any(feature = "dx12", feature = "vulkan"))]
pub(super) const fn transform_bytes(n: usize) -> usize {
    // One uint4 header, one slot and three float4 rows per affine transform.
    16 + n * 52
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Update {
    #[default]
    Unchanged,
    Refit,
    Rebuild,
}
#[derive(Clone, Copy, Debug, Default)]
pub struct SceneStats {
    pub update: Update,
    pub checked_instances: usize,
    pub mesh_builds: usize,
    pub mesh_refits: usize,
    /// Upper bound for GPU-compacted writes, exact for host edits.
    pub instance_writes: usize,
    /// Exact for full builds and single writes. A bound for sparse batches,
    /// since reading partition IDs would serialize CPU and GPU every frame.
    pub partitions_touched_upper_bound: usize,
    /// Host payload, excluding command recording, alignment and initial mesh data.
    pub upload_bytes: usize,
    pub scratch_reused: bool,
    pub top_reused: bool,
}
impl SceneStats {
    pub(super) fn prepared(map: &Acceleration, build: &Build, bytes: usize) -> Self {
        let mut mesh_builds = 0;
        let mut mesh_refits = 0;
        for (i, mesh) in build.meshes.iter().enumerate() {
            let width = build.width(i);
            if width == 0 || map.owns_mesh(i) {
                continue;
            }
            let changed = build.meshes[i..i + width].iter().any(|m| m.refresh);
            if mesh.previous.is_none() {
                mesh_builds += usize::from(mesh.cached.is_none() || changed);
            } else if changed && build.refit_mesh(i) {
                mesh_refits += 1;
            } else if changed {
                mesh_builds += 1;
            }
        }
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        let writes = map.native.metadata.len();
        #[cfg(feature = "metal")]
        let writes = build.instances.len();
        #[cfg(feature = "dx12")]
        let writes = if let Some(records) = map.native.organized_records() {
            mesh_builds += map.native.organized_builds();
            records.len()
        } else {
            writes
        };
        let record_bytes = if map.organized() {
            writes * 64
        } else {
            writes * 16 + usize::from(writes > 0) * 16
        };
        Self {
            checked_instances: 0,
            update: if build.refit {
                Update::Refit
            } else {
                Update::Rebuild
            },
            mesh_builds,
            mesh_refits,
            instance_writes: writes,
            partitions_touched_upper_bound: build
                .partition
                .as_ref()
                .map_or(0, |p| build.instances.len().min(p.count as usize)),
            upload_bytes: bytes + record_bytes + usize::from(build.partition.is_some()) * 32,
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            scratch_reused: map.native.scratch_reused,
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            top_reused: map.native.top_reused,
            #[cfg(feature = "metal")]
            scratch_reused: false,
            #[cfg(feature = "metal")]
            top_reused: false,
        }
    }
}

/// Limits refit age and the fraction of simultaneously moving instances.
/// Zero permits only rebuilds. A rebuild still reuses compatible mesh data.
#[derive(Clone, Copy, Debug)]
pub struct BuildPolicy {
    /// Keep extra valid, zero-mask placements so edits need not change the TLAS count.
    pub growth: super::Growth,
    pub tlas: super::TlasPolicy,
    /// Minimum descriptor count, also useful for pre-sizing a known level.
    pub min_capacity: usize,
    pub max_refits: u32,
    /// Optional top-level age for fixed placements and bounded deformation.
    /// Does not change BLAS maintenance or ordinary transform updates.
    /// Only opt in when animation stays within a predictable local envelope.
    pub pose_top_refits: Option<u32>,
    /// Rebuild after this many complete populations worth of partial
    /// changes. Counts repeated moves too, since they can also expand bounds.
    pub turnover_limit: u32,
    pub max_changed_fraction: f32,
}
impl BuildPolicy {
    /// Bound recurrent rebuilds separately for the two levels. An extended
    /// top-level lifetime must never suppress periodic dynamic BLAS builds.
    pub(super) fn refit_limits(self, age: u32, poses: bool) -> (bool, bool) {
        let top = if poses {
            self.pose_top_refits.unwrap_or(self.max_refits)
        } else {
            self.max_refits
        };
        let period = u64::from(self.max_refits) + 1;
        (age < top, (u64::from(age) + 1).is_multiple_of(period))
    }
    pub(super) fn permits(self, age: u32, writes: usize, changes: usize, active: usize) -> bool {
        age < self.max_refits
            && changes as f32 <= active as f32 * self.max_changed_fraction
            && writes.saturating_add(changes) <= active.saturating_mul(self.turnover_limit as usize)
    }
    pub(super) fn validate(self) -> Result<()> {
        if self.tlas.group_size == 0
            || self.tlas.group_size as usize > super::EXACT
            || self.min_capacity > super::EXACT
            || !(0.0..=1.0).contains(&self.max_changed_fraction)
        {
            return Err(invalid("invalid acceleration build policy"));
        }
        Ok(())
    }
}
impl Default for BuildPolicy {
    fn default() -> Self {
        Self {
            growth: super::Growth::default(),
            tlas: super::TlasPolicy::default(),
            min_capacity: 0,
            max_refits: 96,
            pose_top_refits: None,
            turnover_limit: 4,
            max_changed_fraction: 0.75,
        }
    }
}

pub(super) fn validate(model: Mat4) -> Result<()> {
    if model.row(3) != glam::Vec4::W
        || !model.is_finite()
        || model.determinant() == 0.
        || !model.inverse().is_finite()
    {
        return Err(invalid("queries require a nonsingular affine transform"));
    }
    Ok(())
}
// A group owns one BLAS even when its materials have independent pose streams.
// Give the first cycle evenly spaced deadlines. After the first rebuild every
// group gets the full refit allowance. Idle groups do not spend it.
fn next_age(age: Option<u32>, index: usize, count: usize, limit: u32) -> u32 {
    let age = age.unwrap_or_else(|| {
        let first = (2 * index as u64 + 1) * u64::from(limit) / (2 * count as u64);
        limit - first as u32
    });
    if age < limit { age + 1 } else { 0 }
}

fn spread_pose_rebuilds(build: &mut Build, limit: u32) {
    let Some(groups) = &build.groups else { return };
    let heads = groups
        .widths
        .iter()
        .zip(&build.meshes)
        .filter(|(width, m)| **width != 0 && m.pose.is_some())
        .count();
    let mut index = 0;
    for (i, &width) in groups.widths.iter().enumerate() {
        if width == 0 {
            continue;
        }
        let parts = &mut build.meshes[i..i + width];
        let dirty = parts.iter().any(|m| m.refresh);
        if let Some(pose) = &mut parts[0].pose {
            if dirty {
                // A sole group has no staggered schedule. Do not carry an
                // adaptive override if its last observation has gone stale.
                pose.refit_age = (heads > 1).then(|| next_age(pose.refit_age, index, heads, limit));
            }
            index += 1;
        }
    }
}

impl QueryView {
    // Ordinary descriptors keep their addresses across pose refits. Partition
    // bounds and sampled endpoints still require per-instance invalidation.
    pub(super) fn batch_poses(&self, policy: BuildPolicy) -> bool {
        policy.pose_top_refits.is_some()
            && self.map.built.get()
            && self.map.partition.is_none()
            && self.endpoints == 0
    }

    /// The BLAS input identity stays stable while pose texels advance.
    /// Keep the old version intact until native allocation succeeds.
    pub(super) fn next_inputs(&self) -> Vec<crate::native::runtime::ray::MeshInput> {
        let mut meshes = self.inputs.clone();
        for m in &mut meshes {
            if let Some(p) = &mut m.pose {
                m.refresh = p.changed() || p.pending_refit;
                p.pending_refit = false;
                p.version = p.source.version.get();
            }
        }
        meshes
    }

    // Only the last reference matters. Look at the incoming redirects as
    // well, since the last user of one cut may be the first user of another.
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    fn defer_idle_cuts(&self, build: &mut Build, rows: &[(usize, InstanceKey)]) {
        if build.groups.is_none() || !build.meshes.iter().any(|m| m.lod.is_some()) {
            return;
        }
        let mut uses = std::borrow::Cow::Borrowed(&self.references);
        for &(index, key) in rows {
            let old = self.keys[index].slot;
            if old != key.slot {
                let counts = uses.to_mut();
                counts[old] -= 1;
                counts[key.slot] += 1;
            }
        }
        for i in 0..build.meshes.len() {
            let width = build.width(i);
            if width == 0 || uses[i] != 0 {
                continue;
            }
            let members = &mut build.meshes[i..i + width];
            if members.iter().any(|m| m.lod.is_some()) && uses[i..i + width].iter().all(|&n| n == 0)
            {
                for mesh in members {
                    if mesh.refresh
                        && let Some(p) = &mut mesh.pose
                    {
                        mesh.refresh = false;
                        p.pending_refit = true;
                    }
                }
            }
        }
    }

    pub(super) fn patch(
        &mut self,
        d: &SamplingDevice,
        edits: &[(usize, InstanceKey)],
        policy: BuildPolicy,
    ) -> Result<()> {
        self.apply(d, edits, policy, self.keys.len())
    }
    pub(super) fn apply(
        &mut self,
        d: &SamplingDevice,
        edits: &[(usize, InstanceKey)],
        policy: BuildPolicy,
        n: usize,
    ) -> Result<()> {
        self.update_rows(d, edits, policy, n, &[])
    }

    /// A mesh replacement changes the address in the native record even
    /// when all scalar fields of the corresponding instance key are equal.
    pub(super) fn update_rows(
        &mut self,
        d: &SamplingDevice,
        edits: &[(usize, InstanceKey)],
        policy: BuildPolicy,
        n: usize,
        replacements: &[(usize, MeshInput)],
    ) -> Result<()> {
        let resize = n != self.keys.len();
        let mesh_dirty_flags = self.batch_poses(policy);
        if !resize
            && edits.is_empty()
            && !(mesh_dirty_flags
                && self
                    .inputs
                    .iter()
                    .any(|m| m.pose.as_ref().is_some_and(PoseInput::changed)))
        {
            if self.map.built.get() {
                self.stats = SceneStats::default();
                self.pending = Pending::None;
            }
            return Ok(());
        }
        let revision = self.revision.wrapping_add(1);
        let mut patches: Vec<(usize, Vec<u8>)> = Vec::new();
        // A changed pose updates BLAS bounds in place. Standard TLAS records
        // retain the same transform, mask, corner code and device address.
        // Partitioned updates still need a WRITE_INSTANCE for changed bounds.
        let retain = !resize && self.map.partition.is_none() && self.map.built.get();
        // Changes to a shared pose do not modify a single instance row.
        // Full motion reads the saved vertices. Camera-only visibility reads
        // a per-mesh dirty flag instead of matching per-instance stamps.
        let replace = !replacements.is_empty();
        let poses_only = !replace && retain && edits.iter().all(|(i, k)| self.keys[*i] == *k);
        let changed = if poses_only { &[][..] } else { edits };
        // A retained ordinary TLAS has one fixed descriptor per slot. Its
        // last 16 bytes (ID, mask, flags, address) stay valid across both
        // refits and rebuilds. A material, mesh or policy edit uses full rows.
        let moves = cfg!(any(feature = "dx12", feature = "vulkan"))
            && retain
            && !replace
            && !changed.is_empty()
            && self.map.groups.is_none()
            && !self.map.organized()
            && self.motion.is_none()
            && self.inputs.iter().all(|m| m.pose.is_none())
            && changed.iter().all(|&(i, key)| {
                key == InstanceKey {
                    model: key.model,
                    ..self.keys[i]
                }
            });
        let rows = if moves { &[][..] } else { changed };
        let mut instances = Vec::new();
        if resize {
            let header = self
                .opacity
                .object_header(n, self.endpoints, self.capacity());
            append(&mut patches, 0, &[header]);
        }
        let mut meshes = self.next_inputs();
        for (slot, input) in replacements {
            meshes[*slot] = input.clone();
        }
        for &(index, key) in rows {
            if replace || !retain || self.keys[index] != key {
                if instances.is_empty() {
                    instances.reserve(edits.len());
                }
                instances.push(key.placement(index));
            }
            let offset = 16 + index * 80;
            let input = &meshes[key.slot];
            let row = key.object_rows(
                input,
                self.map.groups.as_deref(),
                index,
                revision,
                &self.opacity,
            );
            append(&mut patches, offset, &row);
        }
        for index in n..self.keys.len() {
            instances.push(super::slots::spare(index, self.keys[0].slot));
        }
        // Masked reserve slots alias the first BLAS. Repoint them as well
        // before the previous allocation is allowed to retire.
        if replace && self.map.groups.is_none() && rows.first().is_some_and(|(i, _)| *i == 0) {
            instances.extend(super::slots::padding(&self.keys, self.capacity()));
        }
        // Retained placements use a separate age limit. A forest of copies
        // should not turn one animated mesh into a full population turnover.
        let affected = edits.len() + self.keys.len().saturating_sub(n);
        let (refit, rebuild_meshes) = if poses_only && mesh_dirty_flags {
            policy.refit_limits(self.refits, true)
        } else {
            (
                policy.permits(self.refits, self.turnover, affected, self.keys.len()),
                false,
            )
        };
        let mut build = Build {
            #[cfg(feature = "dx12")]
            organization: None,
            groups: self.map.groups.clone(),
            resident: moves,
            rebuild_meshes,
            partition: None,
            reuse: Some(self.map.clone()),
            meshes,
            instances,
            count: self.map.count,
            refit,
        };
        #[cfg(feature = "dx12")]
        if let Some(previous) = self.map.native.organization() {
            debug_assert!(!resize && !replace);
            let mut layout = previous.clone();
            for &(index, key) in rows {
                layout.models[index] = key.model;
            }
            build.organization = Some(std::rc::Rc::new(layout));
            super::top::rebuild(&mut build, &self.keys, n, 0);
        }
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        if mesh_dirty_flags && retain && !replace && self.motion.is_none() {
            self.defer_idle_cuts(&mut build, rows);
        }
        // Work on the draft inputs. A failed native allocation must leave
        // the last successful frame's maintenance ages untouched.
        if mesh_dirty_flags {
            spread_pose_rebuilds(&mut build, policy.max_refits);
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            self.maintenance.plan(&mut build, policy.max_refits)?;
        }
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        let consumed = retain
            && !self.static_rows.is_empty()
            && changed.iter().all(|(i, k)| {
                self.inputs[k.slot].pose.is_some() && self.inputs[self.keys[*i].slot].pose.is_some()
            })
            && self.pack_static_rows(d, &mut build);
        if self.map.partition.is_some() {
            if refit {
                build.inherit_partitions();
            } else {
                super::top::rebuild(&mut build, &self.keys, n, policy.tlas.group_size);
            }
        }
        let map = d
            .context
            .adapter
            .acceleration(&build)
            .map_err(crate::NativeError::Recording)?;
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        if consumed || !poses_only {
            self.static_rows.clear();
            if replace || (consumed && build.meshes.iter().any(|m| m.compact.is_some())) {
                d.geometry.borrow_mut().publish(&build, &map, &d.context);
                for m in &mut build.meshes {
                    m.compact = None;
                }
            }
        }
        // Only full row replacements can change the placement's geometry or
        // policy. Rigid moves still invalidate proposals for moved emitters.
        self.parent = (!replace
            && !resize
            && revision != 0
            && ((moves && self.endpoints == 0)
                || edits
                    .iter()
                    .all(|(i, k)| !k.policy.endpoints && k.policy == self.keys[*i].policy)))
        .then(|| std::rc::Rc::downgrade(&self.identity));
        self.streamed_rows = None;
        self.geometry_parent = (!replace
            && !resize
            && rows.iter().all(|(i, k)| {
                let prev = self.keys[*i];
                #[cfg(any(feature = "dx12", feature = "vulkan"))]
                let sibling = k.slot != prev.slot && self.same_pose(prev.slot, k.slot);
                #[cfg(feature = "metal")]
                let sibling = false;
                k.id == prev.id && (k.slot == prev.slot || sibling)
            }))
        .then(|| std::rc::Rc::downgrade(&self.identity));
        self.identity = std::rc::Rc::new(());
        if !poses_only {
            self.transform_revision = std::rc::Rc::downgrade(&self.identity);
        }
        self.host_pose_changes.clear();
        if poses_only || mesh_dirty_flags && !resize && build.meshes.iter().any(|m| m.refresh) {
            self.host_pose_changes
                .extend(build.meshes.iter().map(|m| u32::from(m.refresh)));
        }
        if !resize {
            for &(i, key) in rows {
                if key.slot != self.keys[i].slot {
                    self.references[self.keys[i].slot] -= 1;
                    self.references[key.slot] += 1;
                }
                self.keys[i] = key;
            }
        }
        self.stats = SceneStats::prepared(&map, &build, rows.len() * 80 + usize::from(resize) * 16);
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        self.maintenance.commit(&build);
        // Commit only after the backend accepted the complete allocation.
        // An allocation failure must leave descriptors and cached meshes paired.
        for (slot, input) in replacements {
            self.meshes[*slot] = std::rc::Rc::clone(&input.geometry);
            build.meshes[*slot].previous = Some(*slot);
            build.meshes[*slot].cached = None;
        }
        self.inputs = build.meshes;
        for m in &mut self.inputs {
            m.refresh = false;
        }
        self.turnover = if refit {
            self.turnover.saturating_add(affected)
        } else {
            0
        };
        self.map = map;
        self.refits = if refit { self.refits + 1 } else { 0 };
        self.revision = revision;
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        if moves {
            let mut slots = match std::mem::replace(&mut self.pending, Pending::None) {
                Pending::Transforms(mut slots) => {
                    slots.clear();
                    slots
                }
                _ => Vec::new(),
            };
            slots.reserve(changed.len());
            for (i, key) in changed {
                self.keys[*i].model = key.model;
                slots.push(*i as u32);
            }
            self.stats.instance_writes = slots.len();
            self.stats.upload_bytes = transform_bytes(slots.len());
            self.pending = Pending::Transforms(slots);
            return Ok(());
        }
        self.pending = Pending::Rows(patches);
        Ok(())
    }
}
pub(super) fn append(patches: &mut Vec<(usize, Vec<u8>)>, offset: usize, row: &[[f32; 4]]) {
    if let Some((start, buf)) = patches.last_mut()
        && *start + buf.len() == offset
    {
        buf.extend_from_slice(bytemuck::cast_slice(row));
    } else {
        patches.push((offset, bytemuck::cast_slice(row).to_vec()));
    }
}

#[test]
fn grouped_blas_rebuilds_are_spread_and_age_only_on_new_poses() {
    // Different group sizes share the same update period. The TLAS is due
    // at step 13, when none of the four continually animated BLAS is due.
    let mut ages = [None; 4];
    let mut builds = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
    for step in 1..=40 {
        let mut rebuilt = 0;
        for (i, age) in ages.iter_mut().enumerate() {
            *age = Some(next_age(*age, i, 4, 12));
            if *age == Some(0) {
                rebuilt += 1;
                builds[i].push(step);
            }
        }
        assert!(rebuilt <= 1);
        if step % 13 == 0 {
            assert_eq!(rebuilt, 0);
        }
    }
    assert_eq!(builds[0], [2, 15, 28]);
    assert_eq!(builds[3], [11, 24, 37]);
    assert_eq!(next_age(Some(10), 0, 4, 5), 0);
    assert_eq!(next_age(None, 0, 4, 0), 0);
    assert_eq!(next_age(Some(u32::MAX), 1, 4, u32::MAX), 0);
    assert_eq!(next_age(None, 18, 20, 1), 0);
}

#[test]
fn cumulative_churn_prevents_unbounded_refits() {
    let p = BuildPolicy::default();
    assert!(p.permits(0, 0, 1, 10));
    assert!(!p.permits(0, 0, 8, 10));
    assert!(!p.permits(10, 40, 1, 10));
    assert!(!p.permits(p.max_refits, 0, 0, 10));
}

#[test]
fn bounded_motion_preserves_bottom_maintenance() {
    let mut p = BuildPolicy {
        max_refits: 2,
        pose_top_refits: Some(8),
        ..Default::default()
    };
    assert_eq!(p.refit_limits(2, false), (false, true));
    assert_eq!(p.refit_limits(2, true), (true, true));
    assert_eq!(p.refit_limits(3, true), (true, false));
    assert_eq!(p.refit_limits(5, true), (true, true));
    assert_eq!(p.refit_limits(8, true), (false, true));
    p.max_refits = u32::MAX;
    assert_eq!(p.refit_limits(u32::MAX, false), (false, true));
    p.max_refits = 0;
    assert_eq!(p.refit_limits(0, true), (true, true));
}
