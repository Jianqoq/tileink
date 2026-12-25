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
    mut data: Vec<[f32; 4]>,
    policy: BuildPolicy,
    opacity: &super::opacity::Opacity,
) -> Result<Table> {
    let n = keys.len();
    let cap = policy
        .growth
        .capacity(n, reuse.map_or(0, QueryView::capacity))
        .max(policy.min_capacity.min(EXACT));
    build.count = cap;
    build.instances.extend(padding(keys, cap));
    let revision = reuse.map_or(1, |v| v.revision.wrapping_add(1));
    let start = 1 + 5 * cap;
    data[0][2] = f32::from_bits((start - 1) as u32);
    let Some(old) = reuse.filter(|v| v.capacity() == cap && v.opacity.same_storage(opacity)) else {
        data.resize(start, [0.; 4]);
        opacity.append(&mut data);
        let bytes = bytemuck::cast_slice(&data).to_vec();
        let buffer =
            Buffer::new(&d.context.adapter, bytes.len()).map_err(crate::NativeError::Recording)?;
        return Ok((buffer, vec![(0, bytes)], 0, revision));
    };
    let mut patches = vec![];
    if n != old.keys.len() || data[0][1] != old.endpoints as f32 {
        patches.push((0, bytemuck::bytes_of(&data[0]).to_vec()));
    }
    build.instances.retain(|p| {
        let last = old.keys.get(p.index);
        let m = &build.meshes[p.mesh];
        let Some(key) = keys.get(p.index) else {
            return last.is_some() || m.previous != Some(old.keys[0].slot);
        };
        if last == Some(key) && m.previous == Some(key.slot) && !m.refresh {
            return false;
        }
        let i = 1 + p.index * 5;
        data[i + 4][0] = f32::from_bits(revision);
        super::update::append(&mut patches, i * 16, &data[i..i + 5]);
        last.is_none_or(|k| {
            // A refitted BLAS can change bounds without changing its address.
            m.refresh
                || k.model != key.model
                || (k.alpha == 0) != (key.alpha == 0)
                || k.policy.mask != key.policy.mask
                || m.previous != Some(k.slot)
        })
    });
    build.refit = policy.permits(old.refits, old.turnover, build.instances.len(), n);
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
