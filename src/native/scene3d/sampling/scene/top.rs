//! The engine selects a fixed top-level layout for each query cache.
use super::{QueryView, Result, SamplingDevice, cache::InstanceKey, invalid};
use crate::native::runtime::ray::{Build, partition::Groups};
use std::rc::Rc;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RayGeometry {
    /// Tileink's existing mesh/virtual page selection and triangle BLAS.
    #[default]
    Tileink,
    /// Require native NVIDIA CLAS. A mixed TLAS can use ordinary BLAS for
    /// immutable full-resolution sources and packed rigid cuts alongside
    /// native cluster geometry.
    /// Unsupported devices return a preparation error.
    RtxMegaGeometry,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TlasMode {
    #[default]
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
}
impl Default for TlasPolicy {
    fn default() -> Self {
        Self {
            mode: TlasMode::Standard,
            group_size: 256,
        }
    }
}
impl TlasPolicy {
    pub(super) fn select(self, capacity: usize, limit: u32) -> Result<bool> {
        let supported = limit != 0
            && self.group_size != 0
            && (capacity as u32).div_ceil(self.group_size) <= limit;
        match self.mode {
            TlasMode::Standard => Ok(false),
            TlasMode::Partitioned if !supported => Err(invalid(
                "native PTLAS unavailable or partition count exceeds device limit",
            )),
            TlasMode::Partitioned => Ok(true),
        }
    }
}
impl SamplingDevice {
    /// Whether this logical device supports opacity micromaps in ray queries.
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    #[must_use]
    pub fn supports_opacity_micromaps(&self) -> bool {
        self.supports_ray_queries() && self.context.adapter.opacity_micromaps()
    }

    /// Whether this logical device can build and trace native NVIDIA clusters.
    #[must_use]
    pub fn supports_rtx_mega_geometry(&self) -> bool {
        self.supports_ray_queries() && self.context.adapter.mega_geometry()
    }
    #[must_use]
    pub fn supports_partitioned_queries(&self) -> bool {
        self.supports_ray_queries() && self.context.adapter.partition_limit() != 0
    }
}
/// Size of retained native AS resources, excluding allocator rounding, host
/// staging and shared vertex/index/pose buffers.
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
    /// Number of unique triangle clusters referenced by this view. Instances share them.
    #[must_use]
    pub fn ray_clusters(&self) -> u64 {
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        if self.geometry == RayGeometry::RtxMegaGeometry {
            return self
                .inputs
                .iter()
                .filter(|m| m.clustered)
                .map(|m| u64::from(m.cluster_count()))
                .sum();
        }
        0
    }
    #[must_use]
    pub const fn ray_geometry(&self) -> RayGeometry {
        self.geometry
    }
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
            #[cfg(feature = "dx12")]
            let organized_bytes = self.map.native.organized_bottom_bytes();
            #[cfg(feature = "vulkan")]
            let organized_bytes = 0;
            AccelerationBytes {
                top,
                instances: instances
                    + self
                        .map
                        .assignment
                        .as_ref()
                        .map_or(0, |a| u64::from(a.state.size))
                    + self.motion.as_ref().map_or(0, |m| {
                        m.layout.as_ref().map_or(0, |l| u64::from(l.state.size))
                            + m.world_positions
                                .as_ref()
                                .map_or(0, |b| u64::from(b.state.size))
                    }),
                scratch,
                bottom: organized_bytes
                    + self
                        .map
                        .native
                        .bottom
                        .iter()
                        .enumerate()
                        .filter(|(i, _)| {
                            !self.map.owns_mesh(*i)
                                && self.map.groups.as_ref().is_none_or(|g| g.widths[*i] != 0)
                        })
                        .map(|(_, b)| b.bytes)
                        .sum::<u64>(),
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
    let partitioned = policy.select(build.count, d.context.adapter.partition_limit())?;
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
    fn selection_is_explicit_at_any_capacity() -> Result<()> {
        let mut p = TlasPolicy {
            group_size: 32,
            ..TlasPolicy::default()
        };
        assert_eq!(p.mode, TlasMode::Standard);
        assert!(!p.select(1, 0)?);
        assert!(!p.select(1_000_000, 100_000)?);
        p.mode = TlasMode::Partitioned;
        assert!(p.select(1, 1)?);
        assert!(p.select(128, 4)?);
        assert!(p.select(129, 4).is_err());
        assert!(p.select(1, 0).is_err());
        Ok(())
    }
}
