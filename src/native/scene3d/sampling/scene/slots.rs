//! DXR and Vulkan updates must retain the built descriptor count. A spare
//! is still active in API terms (valid BLAS, invertible matrix, zero mask).
use super::{
    BuildPolicy, EXACT, QueryFlags, QueryView, Result, SamplingDevice,
    cache::{Entry, InstanceKey},
};
use crate::native::runtime::{
    buffer::Buffer,
    ray::{Build, Placement},
};
use std::collections::HashMap;
pub(super) type Record<'a> = (Entry<'a>, &'a super::super::super::Mesh, QueryFlags);
type Table = (Buffer, Vec<(usize, Vec<u8>)>, u32, u32);

// Keep survivors in their old slots, filling holes with tail moves or newcomers.
pub(super) fn ordered<'a>(
    prior: Option<&QueryView>,
    entries: impl Iterator<Item = Record<'a>>,
    active: usize,
) -> Result<Vec<(usize, Record<'a>)>> {
    let Some(old) = prior else {
        return Ok(entries.enumerate().collect());
    };
    let slots = old
        .keys
        .iter()
        .take(active)
        .enumerate()
        .map(|(i, k)| (k.id, i))
        .collect::<HashMap<_, _>>();
    let mut out = vec![None; active];
    let mut extra = Vec::new();
    for row in entries.enumerate() {
        let id = row.1.0.0;
        if let Some(&i) = slots.get(&id)
            && out[i].is_none()
        {
            out[i] = Some(row);
        } else {
            extra.push(row);
        }
    }
    let mut rest = extra.into_iter();
    out.into_iter()
        .map(|r| {
            r.or_else(|| rest.next())
                .ok_or_else(|| super::invalid("missing instance slot"))
        })
        .collect()
}

// A page entering at the front of a scene must not renumber a shared
// mesh in every subsequent object row. Keep all in-range survivors in
// their previous slots. Fill holes with newcomers and displaced tails.
// The returned permutation maps discovery order to the final mesh table.
#[cfg(any(feature = "dx12", feature = "vulkan"))]
pub(super) fn keep_mesh_slots<T>(
    meshes: &mut [T],
    previous: impl Fn(&T) -> Option<usize>,
) -> Vec<usize> {
    let count = meshes.len();
    let mut taken = vec![false; count];
    let mut destination = vec![usize::MAX; count];
    for (mesh, slot) in meshes.iter().zip(&mut destination) {
        if let Some(old) = previous(mesh)
            && old < count
            && !taken[old]
        {
            *slot = old;
            taken[old] = true;
        }
    }
    let holes = (0..count).filter(|&i| !taken[i]);
    let unassigned = destination.iter_mut().filter(|d| **d == usize::MAX);
    for (slot, free) in unassigned.zip(holes) {
        *slot = free;
    }
    let mut remaining = destination.clone();
    for i in 0..count {
        while remaining[i] != i {
            let next = remaining[i];
            meshes.swap(i, next);
            remaining.swap(i, next);
        }
    }
    destination
}

pub(super) fn padding(keys: &[InstanceKey], capacity: usize) -> impl Iterator<Item = Placement> {
    let mesh = keys[0].slot;
    (keys.len()..capacity).map(move |index| spare(index, mesh))
}
pub(super) const fn spare(index: usize, mesh: usize) -> Placement {
    Placement {
        opacity_corners: None,
        index,
        mesh,
        mask: 0,
    }
}
pub(super) fn prepare(
    d: &SamplingDevice,
    reuse: Option<&QueryView>,
    keys: &[InstanceKey],
    build: &mut Build,
    endpoints: u32,
    policy: BuildPolicy,
    opacity: &super::opacity::Opacity,
) -> Result<Table> {
    let n = keys.len();
    let cap = policy
        .growth
        .capacity(n, reuse.map_or(0, QueryView::capacity))
        .max(policy.min_capacity.min(EXACT));
    build.count = cap;
    #[cfg(feature = "dx12")]
    {
        build.organization.take_if(|layout| !layout.fits(cap));
    }
    build.instances.extend(padding(keys, cap));
    let revision = reuse.map_or(1, |v| v.revision.wrapping_add(1));
    let start = 1 + 5 * cap;
    let header = opacity.object_header(n, endpoints, cap);
    #[cfg(feature = "dx12")]
    let header = if let Some(layout) = &build.organization {
        let mut header = header;
        header[2] = f32::from_bits((start - 1 + layout.hits().count().div_ceil(2)) as u32);
        header
    } else {
        header
    };
    let Some(old) = reuse.filter(|v| v.capacity() == cap && v.opacity.same_storage(opacity)) else {
        let mut data = Vec::with_capacity(start);
        data.push(header);
        for (i, key) in keys.iter().enumerate() {
            data.extend(key.object_rows(
                &build.meshes[key.slot],
                build.groups.as_deref(),
                i,
                0,
                opacity,
            ));
        }
        data.resize(start, [0.; 4]);
        #[cfg(feature = "dx12")]
        if let Some(layout) = &build.organization {
            let mut hits = layout.hits();
            while let Some([object, triangle]) = hits.next() {
                let [next_object, next_triangle] = hits.next().unwrap_or_default();
                data.push([object, triangle, next_object, next_triangle].map(f32::from_bits));
            }
        }
        opacity.append(&mut data);
        let bytes = bytemuck::cast_slice(&data).to_vec();
        let buffer =
            Buffer::new(&d.context.adapter, bytes.len()).map_err(crate::NativeError::Recording)?;
        return Ok((buffer, vec![(0, bytes)], 0, revision));
    };
    let mut patches = vec![];
    if n != old.keys.len() || endpoints != old.endpoints {
        patches.push((0, bytemuck::bytes_of(&header).to_vec()));
    }
    // Page aliases sit after the source objects. Inserting or evicting
    // a page can shift unrelated bounds into existing TLAS leaves. A
    // refit would preserve that obsolete spatial grouping. Keep the
    // instance patches and bottom structures, rebuild just the top.
    let alias = |k: &InstanceKey| k.anchor.map(|owner| (owner, k.id));
    let mut aliases_changed = false;
    build.instances.retain(|p| {
        let last = old.keys.get(p.index);
        let m = &build.meshes[p.mesh];
        let Some(key) = keys.get(p.index) else {
            aliases_changed |= last.and_then(alias).is_some();
            return last.is_some() || m.previous != Some(old.keys[0].slot);
        };
        if last == Some(key) && m.previous == Some(key.slot) && !m.refresh {
            return false;
        }
        aliases_changed |= last.and_then(alias) != alias(key);
        let row = key.object_rows(m, build.groups.as_deref(), p.index, revision, opacity);
        super::update::append(&mut patches, (1 + p.index * 5) * 16, &row);
        last.is_none_or(|k| {
            // A refitted BLAS can change bounds without changing its address.
            m.refresh
                || k.model != key.model
                || (k.alpha == 0) != (key.alpha == 0)
                || k.policy.mask != key.policy.mask
                || m.previous != Some(k.slot)
        })
    });
    build.refit = !(aliases_changed && policy.tlas.mode == super::TlasMode::Standard)
        && policy.permits(old.refits, old.turnover, build.instances.len(), n);
    Ok((
        old.objects.clone(),
        patches,
        if build.refit { old.refits + 1 } else { 0 },
        revision,
    ))
}

/// Allocation policy for the native instance array. Counts are bounded by
/// the query ID range. Shrink only below 25% utilization to avoid oscillation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Growth {
    Exact,
    Step(std::num::NonZeroUsize),
    /// Reserve an eighth of the current capacity, rounded to four slots.
    #[default]
    Balanced,
    /// 100 doubles on overflow. Large insertions always fit in one allocation.
    Percent(u16),
}
impl Growth {
    pub(super) fn capacity(self, n: usize, old: usize) -> usize {
        if matches!(self, Self::Exact | Self::Percent(0)) {
            return n;
        }
        if old >= n && n >= old.div_ceil(4) {
            return old;
        }
        let base = if old == 0 || n < old { n } else { old };
        match self {
            Self::Step(step) => n.checked_next_multiple_of(step.get()).unwrap_or(EXACT),
            Self::Balanced => (base + base.div_ceil(8)).max(n).next_multiple_of(4),
            Self::Percent(rate) => {
                ((base as u64 * (100 + u64::from(rate))).div_ceil(100)).min(EXACT as u64) as usize
            }
            Self::Exact => n,
        }
        .clamp(n, EXACT)
    }
}
impl InstanceKey {
    pub(super) fn placement(self, index: usize) -> Placement {
        Placement {
            index,
            mesh: self.slot,
            mask: self.policy.mask,
            opacity_corners: self.opacity_corners(),
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    #[test]
    fn mesh_slots_handle_growth_eviction_and_displaced_tails() {
        for prior in [
            vec![],
            vec![None, Some(0), Some(1)],
            vec![Some(4), Some(2), None, Some(0)],
            vec![Some(1), Some(1), Some(3), Some(0)],
        ] {
            let mut indices = (0..prior.len()).collect::<Vec<_>>();
            let mapping = keep_mesh_slots(&mut indices, |&i| prior[i]);
            for (i, &slot) in mapping.iter().enumerate() {
                assert_eq!(indices[slot], i);
                if let Some(old) = prior[i]
                    && old < prior.len()
                    && !prior[..i].contains(&Some(old))
                {
                    assert_eq!(slot, old);
                }
            }
        }
    }

    #[test]
    fn growth_rounding_hysteresis_and_hardware_limit() {
        use std::num::NonZeroUsize;
        assert_eq!(Growth::default().capacity(100_000, 0), 112_500);
        assert_eq!(Growth::Exact.capacity(17, 20), 17);
        assert_eq!(
            Growth::Step(NonZeroUsize::new(16).unwrap()).capacity(17, 16),
            32
        );
        assert_eq!(Growth::Step(NonZeroUsize::MAX).capacity(2, 1), EXACT);
        let doubling = Growth::Percent(100);
        assert_eq!(doubling.capacity(17, 16), 32);
        assert_eq!(doubling.capacity(16, 32), 32);
        assert_eq!(doubling.capacity(15, 32), 32);
        assert_eq!(doubling.capacity(1000, 16), 1000);
        assert_eq!(doubling.capacity(EXACT, EXACT - 1), EXACT);
        assert_eq!(Growth::Percent(0).capacity(17, 16), 17);
    }
}
