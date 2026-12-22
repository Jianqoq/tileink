//! Independent cursors avoid a scene scan for rigid edits. Arbitrary callbacks,
//! animated buffers and view-dependent LOD require a fresh policy evaluation.
use super::super::super::Scene3D;
use super::{QueryCache, QueryFlags, QueryView, Result, invalid};
use std::rc::Rc;
impl Scene3D<'_> {
    /// Default query flags with journal-based transform updates.
    /// # Errors
    /// As for [`Self::queries`].
    pub fn tracked_queries<'s>(&'s self, cache: &'s mut QueryCache) -> Result<&'s QueryView> {
        cache.policy.validate()?;
        let (token, log) = self.journal();
        let delta = cache.cursor.as_ref().and_then(|(weak, at)| {
            let n = usize::try_from(self.revision().wrapping_sub(*at)).ok()?;
            (weak.ptr_eq(&Rc::downgrade(token)) && n <= log.len()).then_some(n)
        });
        let mut complete = false;
        if let Some(n) = delta
            && let Some(v) = cache.view.as_mut()
            && v.map.built.get()
            && (
                cache.policy.growth,
                cache.policy.min_capacity,
                cache.policy.tlas,
            ) == v.allocation
            && cache.lod.is_none()
        {
            cache.edits.clear();
            let mut batch = super::membership::Batch {
                sorted: true,
                ..Default::default()
            };
            complete = true;
            let mut dirty = log.iter().skip(log.len() - n).copied().collect::<Vec<_>>();
            dirty.sort_unstable();
            dirty.dedup();
            for id in dirty {
                let existing = v
                    .order
                    .binary_search_by_key(&id, |i| v.keys[*i].id)
                    .ok()
                    .map(|j| v.order[j]);
                let Some(item) = self.entries.get(&id) else {
                    if let Some(i) = existing {
                        batch.remove.push(i);
                    }
                    continue;
                };
                if item.geometry.stream.is_some() {
                    complete = false;
                    break;
                }
                if let Some(i) = existing {
                    let mut key = v.keys[i];
                    if !item.geometry.original.holds_exact(&v.meshes[key.slot]) {
                        complete = false;
                        break;
                    }
                    if key.model != item.model {
                        super::update::validate(item.model)?;
                        key.model = item.model;
                        cache.edits.push((i, key));
                    }
                } else if let Some(slot) = v
                    .meshes
                    .iter()
                    .position(|m| item.geometry.original.holds_exact(m))
                {
                    batch.add.push(super::cache::InstanceKey {
                        material: 0,
                        id,
                        slot,
                        model: item.model,
                        policy: QueryFlags::default(),
                        limit: 0,
                        anchor: None,
                        alpha: 0,
                        uv_pattern: item.geometry.original.uv_pattern,
                    });
                } else {
                    complete = false;
                    break;
                }
            }
            if complete {
                if batch.add.is_empty() && batch.remove.is_empty() {
                    cache.edits.sort_unstable_by_key(|e| e.0);
                    v.patch(&cache.device, &cache.edits, cache.policy)?;
                } else {
                    complete = v.batch(&cache.device, cache.policy, batch, &mut cache.edits)?;
                }
                v.stats.checked_instances = n;
            }
        }
        if !complete {
            self.queries(cache, |_| QueryFlags::default())?;
        }
        let v = cache
            .view
            .as_ref()
            .ok_or_else(|| invalid("missing query view"))?;
        if cache.lod.is_none() && (complete || v.inputs.iter().all(|m| m.pose.is_none())) {
            cache.cursor = Some((Rc::downgrade(token), self.revision()));
        }
        Ok(v)
    }
}

impl QueryCache {
    /// Apply just the changed hit slots of the last submitted rigid scene.
    /// Slot numbers are local to this snapshot. Use scene.queries after
    /// membership, material, mesh or policy changes. No callback or O(N) scan.
    /// # Errors
    /// Rejects stale layouts, animated or streamed scenes, repeated slots,
    /// invalid transforms and changes made before the last submission.
    pub fn edit_transforms(
        &mut self,
        changes: impl IntoIterator<Item = (usize, glam::Mat4)>,
    ) -> Result<&QueryView> {
        self.edit_rigid(changes, |_, slot| Some(slot))
    }

    // Public PBR instance indices are in scene order. They need not be the
    // hit slots retained across a membership change or a reordered submission.
    pub(in crate::native::scene3d) fn edit_scene_transforms(
        &mut self,
        changes: &[(usize, glam::Mat4)],
    ) -> Result<()> {
        self.edit_rigid(changes.iter().copied(), QueryView::slot)?;
        Ok(())
    }

    fn edit_rigid(
        &mut self,
        changes: impl IntoIterator<Item = (usize, glam::Mat4)>,
        resolve: impl Fn(&QueryView, usize) -> Option<usize>,
    ) -> Result<&QueryView> {
        self.policy.validate()?;
        let v = self
            .view
            .as_mut()
            .filter(|v| {
                v.map.built.get()
                    && v.motion.is_none()
                    && v.allocation
                        == (
                            self.policy.growth,
                            self.policy.min_capacity,
                            self.policy.tlas,
                        )
                    && v.pages.is_empty()
                    && v.transform_count() == v.keys.len()
                    && v.inputs.iter().all(|m| m.pose.is_none())
                    && self.lod.is_none()
            })
            .ok_or_else(|| invalid("submit rigid scene before slot edits"))?;
        self.edits.clear();
        for (index, model) in changes {
            let slot = resolve(v, index).ok_or_else(|| invalid("unknown query slot"))?;
            let mut key = *v
                .keys
                .get(slot)
                .ok_or_else(|| invalid("unknown query slot"))?;
            super::update::validate(model)?;
            key.model = model;
            self.edits.push((slot, key));
        }
        self.edits.sort_unstable_by_key(|e| e.0);
        if self.edits.windows(2).any(|w| w[0].0 == w[1].0) {
            return Err(invalid("duplicate query slot"));
        }
        let checked = self.edits.len();
        self.edits.retain(|(i, k)| v.keys[*i].model != k.model);
        v.patch(&self.device, &self.edits, self.policy)?;
        v.stats.checked_instances = checked;
        self.cursor = None;
        Ok(v)
    }
}
