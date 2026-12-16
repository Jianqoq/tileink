//! Policy is per cache. Automatic selection needs a negotiated native backend
//! and enough active instances to amortize the partition table.
use super::{QueryView, Result, SamplingDevice, cache::InstanceKey, invalid};
use crate::native::runtime::ray::{Build, partition::Groups};
use std::rc::Rc;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TlasMode {
    #[default]
    /// Use native partitions only above the configured threshold and within device limits.
    Auto,
    /// Always use a conventional hardware TLAS.
    Standard,
    /// Require native partitions. Unsupported devices return a preparation error.
    Partitioned,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TlasPolicy {
    pub mode: TlasMode,
    /// Spatial grouping target and hard limit for an individual partition.
    pub group_size: u32,
    /// Minimum active count for automatic partitioning. Spare capacity does not count.
    pub auto_min_instances: usize,
    /// Cap the per-slot PTLAS input (104-byte records, 4-byte grouping and
    /// 32-byte header). Native AS and driver scratch are accounted separately.
    pub auto_input_budget: u64,
}
impl Default for TlasPolicy {
    fn default() -> Self {
        Self {
            mode: TlasMode::Auto,
            group_size: 256,
            auto_min_instances: 524_288,
            auto_input_budget: u64::MAX,
        }
    }
}
impl TlasPolicy {
    pub(super) fn select(self, active: usize, capacity: usize, limit: u32) -> Result<bool> {
        let supported = limit != 0 && (capacity as u32).div_ceil(self.group_size) <= limit;
        match self.mode {
            TlasMode::Standard => Ok(false),
            TlasMode::Auto => Ok(supported
                && active >= self.auto_min_instances
                && 32 + 108 * capacity as u64 <= self.auto_input_budget),
            TlasMode::Partitioned if !supported => Err(invalid(
                "native PTLAS unavailable or partition count exceeds device limit",
            )),
            TlasMode::Partitioned => Ok(true),
        }
    }
}
impl SamplingDevice {
    #[must_use]
    pub fn supports_partitioned_queries(&self) -> bool {
        self.supports_ray_queries() && self.context.adapter.partition_limit() != 0
    }
}
/// Size of retained native AS resources, excluding allocator rounding, host
/// staging and shared vertex/index/pose buffers. Includes spare capacity shared across automatic layout changes.
#[derive(Debug, Default, Clone, Copy)]
pub struct AccelerationBytes {
    pub top: u64,
    pub instances: u64,
    pub scratch: u64,
    pub bottom: u64,
}
impl AccelerationBytes {
    #[must_use]
    pub const fn total(self) -> u64 {
        self.top + self.instances + self.scratch + self.bottom
    }
}
impl QueryView {
    #[must_use]
    pub const fn tlas_mode(&self) -> TlasMode {
        if self.map.partition.is_some() {
            TlasMode::Partitioned
        } else {
            TlasMode::Standard
        }
    }
    #[must_use]
    pub fn partition_count(&self) -> u32 {
        self.map.partition.as_ref().map_or(0, |g| g.count)
    }
    #[must_use]
    pub fn acceleration_bytes(&self) -> AccelerationBytes {
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        {
            let [top, instances, scratch] = self.map.native.bytes();
            AccelerationBytes {
                top,
                instances: instances
                    + self
                        .map
                        .assignment
                        .as_ref()
                        .map_or(0, |a| u64::from(a.state.size))
                    + self
                        .motion
                        .as_ref()
                        .map_or(0, |m| u64::from(m.layout.state.size)),
                scratch,
                bottom: self.map.native.bottom.iter().map(|b| b.bytes).sum(),
            }
        }
        #[cfg(feature = "metal")]
        AccelerationBytes::default()
    }
}
pub(super) fn plan(
    d: &SamplingDevice,
    policy: TlasPolicy,
    build: &mut Build,
    keys: &[InstanceKey],
    old: Option<&QueryView>,
) -> Result<()> {
    let partitioned =
        policy.select(keys.len(), build.count, d.context.adapter.partition_limit())?;
    build.switchable = partitioned && policy.mode == TlasMode::Auto;
    let matching = old.is_some_and(|v| {
        v.capacity() == build.count
            && (v.map.partition.is_some() == partitioned)
            && v.map
                .partition
                .as_ref()
                .is_none_or(|g| g.size == policy.group_size)
    });
    if partitioned && matching && build.refit && !build.instances.is_empty() {
        build.inherit_partitions();
    } else if partitioned || !matching {
        build.refit = false;
        rebuild(
            build,
            keys,
            keys.len(),
            if partitioned { policy.group_size } else { 0 },
        );
    }
    Ok(())
}
/// Expand a sparse update only for a fresh native build. Changed placements
/// take precedence over the previous snapshot, including tail moves.
pub(super) fn rebuild(build: &mut Build, keys: &[InstanceKey], n: usize, size: u32) {
    if build.instances.len() != build.count {
        let mut changes = std::mem::take(&mut build.instances).into_iter().peekable();
        build.instances = (0..build.count)
            .map(|index| {
                if changes.peek().is_some_and(|p| p.index == index)
                    && let Some(p) = changes.next()
                {
                    return p;
                }
                if index >= n {
                    return super::slots::spare(index, keys[0].slot);
                }
                keys[index].placement(index)
            })
            .collect();
    }
    if size != 0 {
        build.partition = Some(Rc::new(Groups::new(build.count, size)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn automatic_choice_accounts_for_capacity_and_device_limits() -> Result<()> {
        let mut p = TlasPolicy {
            group_size: 32,
            auto_min_instances: 100,
            ..TlasPolicy::default()
        };
        assert!(!p.select(99, 128, 4)?);
        p.auto_input_budget = 32 + 128 * 108 - 1;
        assert!(!p.select(100, 128, 4)?);
        p.auto_input_budget += 1;
        assert!(p.select(100, 128, 4)?);
        assert!(!p.select(100, 129, 4)?);
        assert!(!p.select(100, 128, 0)?);
        p.mode = TlasMode::Partitioned;
        assert!(p.select(1, 1, 1)?);
        assert!(p.select(100, 129, 4).is_err());
        assert!(p.select(100, 128, 0).is_err());
        p.mode = TlasMode::Standard;
        assert!(!p.select(100, 128, 4)?);
        Ok(())
    }
}
