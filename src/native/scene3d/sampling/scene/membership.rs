//! Sparse membership updates. Fill holes from surviving tails and new entries.
//! Keep the external order separate from the dense hit IDs so batch churn
//! doesn't repack unchanged transforms or rebuild a per-scene hash table.
use super::{BuildPolicy, QueryView, Result, SamplingDevice, cache::InstanceKey, invalid};
impl QueryView {
    fn can_resize(&self, n: usize, policy: BuildPolicy) -> bool {
        self.map.built.get()
            && n > 0
            && self.endpoints == 0
            && self.allocation == (policy.growth, policy.min_capacity, policy.tlas)
            && policy
                .growth
                .capacity(n, self.capacity())
                .max(policy.min_capacity.min(super::EXACT))
                == self.capacity()
    }

    pub(super) fn batch(
        &mut self,
        d: &SamplingDevice,
        policy: BuildPolicy,
        mut changes: Batch,
        edits: &mut Vec<(usize, InstanceKey)>,
    ) -> Result<bool> {
        let old = self.keys.len();
        let n = old - changes.remove.len() + changes.add.len();
        if n > super::EXACT
            || !self.can_resize(n, policy)
            || changes.add.iter().any(|k| k.policy.endpoints)
        {
            return Ok(false);
        }
        // Pose edits preserve the source geometry and opacity index. Only
        // additions and removals can change the mask layout between builds.
        let mut irregular_masks = self.irregular_masks;
        let mut refs = self.references.clone();
        changes.remove.sort_unstable();
        for &i in &changes.remove {
            irregular_masks -= usize::from(self.keys[i].irregular_mask(d.context.backend()));
            refs[self.keys[i].slot] -= 1;
        }
        let mut added_ids = std::collections::HashSet::new();
        for key in &changes.add {
            // New material bindings can invalidate a shared BLAS micromap
            // or introduce an uncharted mesh into the all-charted variant.
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            if self.inputs[key.slot].cutout.is_some()
                || (key.alpha != 0 && self.opacity.has_uv_table())
            {
                return Ok(false);
            }
            if self.ids.contains(&key.id) || !added_ids.insert(key.id) {
                return Err(invalid("duplicate query instance ID"));
            }
            super::update::validate(key.model)?;
            irregular_masks += usize::from(key.irregular_mask(d.context.backend()));
            refs[key.slot] += 1;
        }
        if refs.contains(&0) {
            return Ok(false);
        }
        let mut free = changes
            .remove
            .iter()
            .copied()
            .take_while(|&i| i < n)
            .chain(old..n);
        let mut moved = Vec::new();
        // Apply transforms before relocating the tail. A changed tail must
        // appear exactly once at its destination in the native write list.
        edits.sort_unstable_by_key(|e| e.0);
        for i in n..old {
            if changes.remove.binary_search(&i).is_ok() {
                continue;
            }
            let dest = free
                .next()
                .ok_or_else(|| invalid("missing placement slot"))?;
            moved.push((i, dest));
        }
        let mut tail = Vec::with_capacity(moved.len());
        for &(i, dest) in &moved {
            let key = edits
                .binary_search_by_key(&i, |e| e.0)
                .map_or(self.keys[i], |j| edits[j].1);
            // The appended destinations can break the search order, so
            // defer all insertions until every source has been resolved.
            tail.push((dest, key));
        }
        edits.retain(|e| e.0 < n);
        edits.append(&mut tail);
        let start = edits.len();
        edits.extend(free.zip(changes.add));
        let new_slots = edits[start..].iter().map(|e| e.0).collect::<Vec<_>>();
        edits.sort_unstable_by_key(|e| e.0);
        if edits
            .first()
            .is_some_and(|(i, k)| *i == 0 && k.slot != self.keys[0].slot)
        {
            return Ok(false);
        }
        let removed = changes
            .remove
            .iter()
            .map(|&i| self.keys[i].id)
            .collect::<Vec<_>>();
        self.apply(d, edits, policy, n)?;
        self.parent = None;
        if !removed.is_empty() {
            if self.linear && changes.remove.iter().copied().eq(old - removed.len()..old) {
                self.order.truncate(old - removed.len());
            } else {
                self.linear = false;
                self.order.retain_mut(|i| {
                    if changes.remove.binary_search(i).is_ok() {
                        return false;
                    }
                    if *i >= n
                        && let Ok(j) = moved.binary_search_by_key(i, |e| e.0)
                    {
                        *i = moved[j].1;
                    }
                    true
                });
            }
            for id in removed {
                self.ids.remove(&id);
            }
        }
        self.ids.extend(added_ids);
        self.irregular_masks = irregular_masks;
        self.references = refs;
        if n != old {
            self.keys.truncate(n);
            for &(i, key) in edits.iter() {
                if i == self.keys.len() {
                    self.keys.push(key);
                } else {
                    self.keys[i] = key;
                }
            }
        }
        // Ordered tail additions are common in streamed worlds. Do not
        // scan the entire order or resort unchanged IDs on this path.
        let append_only = !changes.sorted
            || self
                .order
                .last()
                .zip(new_slots.first())
                .is_none_or(|(&a, &b)| self.keys[a].id < self.keys[b].id);
        self.order.extend(new_slots);
        if !append_only {
            self.order.sort_by_key(|&i| self.keys[i].id);
            self.linear = false;
        }
        Ok(true)
    }
}

#[derive(Default)]
pub(super) struct Batch {
    pub remove: Vec<usize>,
    pub add: Vec<InstanceKey>,
    pub sorted: bool,
}
