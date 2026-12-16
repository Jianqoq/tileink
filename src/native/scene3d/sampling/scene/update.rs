//! Slot edits can reuse a fixed native capacity. Both the native
//! descriptor changes and the matching shader records travel in the same job.
use super::{QueryView, Result, SamplingDevice, cache::InstanceKey, invalid};
use crate::native::runtime::ray::{Acceleration, Build, Placement};
use glam::Mat4;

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
    pub instance_writes: usize,
    pub partitions_touched: usize,
    /// Host payload, excluding command recording, alignment and initial mesh data.
    pub upload_bytes: usize,
    pub scratch_reused: bool,
    pub top_reused: bool,
}
impl SceneStats {
    pub(super) fn prepared(map: &Acceleration, build: &Build, bytes: usize) -> Self {
        Self {
            checked_instances: 0,
            update: if build.refit {
                Update::Refit
            } else {
                Update::Rebuild
            },
            mesh_builds: build
                .meshes
                .iter()
                .filter(|x| {
                    if x.refresh {
                        x.previous.is_none() || !build.refit
                    } else {
                        x.previous.is_none() && x.cached.is_none()
                    }
                })
                .count(),
            mesh_refits: build
                .meshes
                .iter()
                .filter(|x| x.previous.is_some() && x.refresh && build.refit)
                .count(),
            instance_writes: build.instances.len(),
            partitions_touched: build
                .partition
                .as_ref()
                .map_or(0, |p| p.touched(&build.instances)),
            upload_bytes: bytes
                + if build.partition.is_some() {
                    build.instances.len() * 104 + 32
                } else {
                    build.instances.len() * 64
                },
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
    pub max_changed_fraction: f32,
}
impl BuildPolicy {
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
impl QueryView {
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
        let resize = n != self.keys.len();
        if !resize && edits.is_empty() {
            if self.map.built.get() {
                self.stats = SceneStats::default();
                self.patches.clear();
            }
            return Ok(());
        }
        let revision = self.revision.wrapping_add(1);
        let mut patches: Vec<(usize, Vec<u8>)> = Vec::new();
        let mut instances = Vec::with_capacity(edits.len());
        if resize {
            let header = [
                n as f32,
                self.endpoints as f32,
                f32::from_bits((5 * self.capacity()) as u32),
                0.,
            ];
            append(&mut patches, 0, &[header]);
        }
        for &(index, key) in edits {
            let [a, b, c, _] = key.model.transpose().to_cols_array_2d();
            instances.push(Placement {
                non_opaque: key.alpha != 0,
                index,
                mesh: key.slot,
                mask: key.policy.mask,
                transform: [a, b, c],
            });
            let offset = 16 + index * 80;
            let input = &self.inputs[key.slot];
            let row = [
                [
                    key.slot as f32,
                    (input.indices / 3) as f32,
                    key.limit as f32,
                    input.layout(),
                ],
                a,
                b,
                c,
                [f32::from_bits(revision), f32::from_bits(key.alpha), 0., 0.],
            ];
            append(&mut patches, offset, &row);
        }
        for index in n..self.keys.len() {
            instances.push(super::slots::spare(index, self.keys[0].slot));
        }
        let refit = self.refits < policy.max_refits
            && instances.len() as f32 <= self.keys.len() as f32 * policy.max_changed_fraction;
        let mut meshes = self.inputs.clone();
        for m in &mut meshes {
            if let Some(p) = &mut m.pose {
                m.refresh = p.changed();
                p.version = p.image.content_version.get();
            }
        }
        let mut build = Build {
            partition: None,
            reuse: Some(self.map.clone()),
            meshes,
            instances,
            count: self.map.count,
            refit,
        };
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
        // Permit one-step reuse only for an unchanged proposal domain.
        self.parent = (!resize
            && revision != 0
            && edits
                .iter()
                .all(|(i, k)| !k.policy.endpoints && k.policy == self.keys[*i].policy))
        .then(|| std::rc::Rc::downgrade(&self.identity));
        self.identity = std::rc::Rc::new(());
        if !resize {
            for &(i, key) in edits {
                self.keys[i] = key;
            }
        }
        self.stats =
            SceneStats::prepared(&map, &build, edits.len() * 80 + usize::from(resize) * 16);
        self.inputs = build.meshes;
        for m in &mut self.inputs {
            m.refresh = false;
        }
        self.map = map;
        self.refits = if refit { self.refits + 1 } else { 0 };
        self.revision = revision;
        self.patches = patches;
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
