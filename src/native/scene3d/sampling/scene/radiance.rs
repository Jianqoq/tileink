//! Optional indirect light reuse. Only `SHaRC` keeps world-space history.
use super::{Result, invalid};

pub(super) const SHARC_BYTES: u32 = 40;

#[derive(Default, Clone, Copy, Debug, PartialEq)]
pub enum RadianceCache {
    #[default]
    Native,
    /// Experimental, same-frame spatial reuse of diffuse indirect lighting.
    /// The finest voxel edge is in scene units. This approximate mode never
    /// supplies history to another frame. Use Native for reference images.
    Orca {
        /// Percentage of screen pixels selected as seeds. At 100% bypass the cache.
        seed_percent: f32,
        /// Smallest cell size in world units.
        voxel_size: f32,
    },
    /// Spatially hashed radiance accumulated across successive frames of one view.
    Sharc,
    /// ORCA first, then the temporal hash on a miss. Both use the same seed paths.
    OrcaSharc {
        /// Percentage of pixels used by the shared seed pass.
        seed_percent: f32,
        /// ORCA's finest cell in world units. `SHaRC` uses its own distance scale.
        voxel_size: f32,
    },
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum CacheKind {
    Orca,
    Sharc,
    Both,
}
impl CacheKind {
    pub const fn orca(self) -> bool {
        !matches!(self, Self::Sharc)
    }
    pub const fn sharc(self) -> bool {
        !matches!(self, Self::Orca)
    }
}
#[derive(Clone, Copy)]
pub(super) struct FrameSeeds {
    pub kind: CacheKind,
    pub count: u32,
    pub rows: u32,
    pub scale: f32,
}

// The key also selects which cache routines are compiled into the kernel.
// Different percentages can share a pipeline when their dispatches match.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct SeedGrid {
    pub kind: CacheKind,
    pub extent: [u32; 2],
    pub cell: Option<[u32; 2]>,
}
impl FrameSeeds {
    pub fn grid(self, [w, h]: [u32; 2]) -> SeedGrid {
        let cols = self.count.div_ceil(self.rows);
        SeedGrid {
            kind: self.kind,
            extent: [cols, self.rows],
            cell: (self.count.is_multiple_of(self.rows)
                && w.is_multiple_of(cols)
                && h.is_multiple_of(self.rows))
            .then_some([w / cols, h / self.rows]),
        }
    }
}

impl RadianceCache {
    /// One full path in each 4x4 region for an evenly divisible viewport.
    pub const DEFAULT_ORCA_SEED_PERCENT: f32 = 6.25;
    /// Smallest cell in scene units. Larger levels double its side length.
    pub const DEFAULT_ORCA_VOXEL_SIZE: f32 = 0.0625;
    /// One extra update path per 8×8 cell for an evenly divisible viewport.
    /// The camera still samples every pixel. Joint updates use ORCA's budget.
    pub const SHARC_SEED_PERCENT: f32 = 100. / 64.;

    #[must_use]
    pub const fn uses_sharc(self) -> bool {
        matches!(self, Self::Sharc | Self::OrcaSharc { .. })
    }

    /// Returns the ORCA seed percentage and cell size when enabled.
    #[must_use]
    pub const fn orca_settings(self) -> Option<(f32, f32)> {
        match self {
            Self::Orca {
                seed_percent,
                voxel_size,
            }
            | Self::OrcaSharc {
                seed_percent,
                voxel_size,
            } => Some((seed_percent, voxel_size)),
            _ => None,
        }
    }

    /// Toggle spatial hashing without changing the ORCA controls.
    #[must_use]
    pub const fn with_sharc(self, enabled: bool) -> Self {
        match (self.orca_settings(), enabled) {
            (Some((seed_percent, voxel_size)), true) => Self::OrcaSharc {
                seed_percent,
                voxel_size,
            },
            (Some((seed_percent, voxel_size)), false) => Self::Orca {
                seed_percent,
                voxel_size,
            },
            (None, true) => Self::Sharc,
            (None, false) => Self::Native,
        }
    }

    /// Enable ORCA with the current or default settings, or disable it independently.
    #[must_use]
    pub const fn with_orca(self, enabled: bool) -> Self {
        if !enabled {
            Self::Native.with_sharc(self.uses_sharc())
        } else if self.orca_settings().is_some() {
            self
        } else {
            Self::Orca {
                seed_percent: Self::DEFAULT_ORCA_SEED_PERCENT,
                voxel_size: Self::DEFAULT_ORCA_VOXEL_SIZE,
            }
            .with_sharc(self.uses_sharc())
        }
    }

    /// Exact number of seed pixels, rounded to the nearest pixel (minimum one).
    /// This is the seed budget. Misses and unsuitable materials still trace full paths.
    /// # Errors
    /// Rejects empty or oversized images and percentages outside (0, 100].
    pub fn orca_seed_count(percent: f32, [w, h]: [u32; 2]) -> Result<u32> {
        if !(percent > 0. && percent <= 100.) || w == 0 || h == 0 || w > 65535 || h > 65535 {
            return Err(invalid(
                "ORCA needs a valid frame and a seed percentage in (0, 100]",
            ));
        }
        Ok(((f64::from(w * h) * f64::from(percent) / 100.).round() as u32).clamp(1, w * h))
    }

    pub(super) fn frame_seeds(self, size: [u32; 2]) -> Result<Option<FrameSeeds>> {
        self.frame_seeds_with_rate(size, Self::SHARC_SEED_PERCENT)
    }

    pub(super) fn frame_seeds_with_rate(
        self,
        size: [u32; 2],
        update_percent: f32,
    ) -> Result<Option<FrameSeeds>> {
        let (kind, seed_percent, voxel_size) = match self {
            Self::Native => return Ok(None),
            Self::Sharc => (CacheKind::Sharc, update_percent, 1.),
            Self::Orca {
                seed_percent,
                voxel_size,
            } => (CacheKind::Orca, seed_percent, voxel_size),
            Self::OrcaSharc {
                seed_percent,
                voxel_size,
            } => (CacheKind::Both, seed_percent, voxel_size),
        };
        let count = Self::orca_seed_count(seed_percent, size)?;
        let scale = voxel_size.recip();
        if !(voxel_size > 0. && voxel_size.is_normal() && scale.is_normal()) {
            return Err(invalid(
                "ORCA needs a finite positive voxel size and reciprocal",
            ));
        }
        let [w, h] = size;
        if count == w * h {
            if kind == CacheKind::Both {
                return Self::Sharc.frame_seeds_with_rate(size, update_percent);
            }
            return Ok(None);
        }
        // Each row has floor(count/rows) or ceil(count/rows) nonempty
        // horizontal cells. Integer partitions give exactly count distinct seeds.
        let rows = ((f64::from(h) * f64::from(count) / f64::from(w))
            .sqrt()
            .round() as u32)
            .clamp(count.div_ceil(w), count.min(h));
        Ok(Some(FrameSeeds {
            kind,
            count,
            rows,
            scale,
        }))
    }

    pub(in crate::native::scene3d) fn for_view(self, size: [u32; 2]) -> Result<Self> {
        // A full seed budget performs exactly the Native calculation. Reusing
        // the canonical settings avoids a pointless viewport/history reset.
        Ok(match self.frame_seeds(size)? {
            None => Self::Native,
            Some(s) if s.kind == CacheKind::Sharc => Self::Sharc,
            Some(_) => self,
        })
    }
}

#[test]
fn radiance_cache_switches_are_independent_and_share_one_seed_batch() {
    use RadianceCache as C;
    let size = [1920, 1080];
    let standalone = C::Native.with_sharc(true);
    let orca = C::Orca {
        seed_percent: 3.,
        voxel_size: 0.125,
    };
    let both = orca.with_sharc(true);
    assert_eq!(both.with_sharc(false), orca);
    assert_eq!(both.with_orca(false), standalone);
    assert_eq!(both.with_orca(true), both);
    assert_eq!(
        standalone.with_orca(true),
        C::Native.with_orca(true).with_sharc(true)
    );
    assert_eq!(standalone.with_sharc(false), C::Native);
    let seeds = both.frame_seeds(size).unwrap().unwrap();
    assert_eq!(seeds.count, 62_208);
    assert_eq!(seeds.scale, 8.);
    assert_eq!(seeds.grid(size).kind, CacheKind::Both);
    let updates = standalone.frame_seeds(size).unwrap().unwrap();
    assert_eq!(updates.count, 32_400);
    assert_eq!(updates.grid(size).cell, Some([8, 8]));
    assert_eq!(
        C::OrcaSharc {
            seed_percent: 100.,
            voxel_size: 0.125
        }
        .for_view(size)
        .unwrap(),
        C::Sharc
    );
    assert_eq!(both.for_view([1, 1]).unwrap(), C::Native);
    assert!(
        C::OrcaSharc {
            seed_percent: 2.,
            voxel_size: f32::NAN
        }
        .for_view(size)
        .is_err()
    );
}

#[test]
fn orca_seed_percent_is_exact_and_full_coverage_uses_native() {
    let size = [1920, 1080];
    let count = RadianceCache::orca_seed_count;
    let orca = |seed_percent| RadianceCache::Orca {
        seed_percent,
        voxel_size: RadianceCache::DEFAULT_ORCA_VOXEL_SIZE,
    };
    assert_eq!(count(3., size).unwrap(), 62_208);
    assert_eq!(
        count(RadianceCache::DEFAULT_ORCA_SEED_PERCENT, size).unwrap(),
        129_600
    );
    assert_eq!(count(100., size).unwrap(), 2_073_600);
    assert_eq!(count(100., [65_535; 2]).unwrap(), 65_535u32.pow(2));
    for invalid in [f32::NAN, f32::INFINITY, -1., 0., 100.01] {
        assert!(count(invalid, size).is_err());
    }
    for invalid in [[0, 1], [1, 0], [1, 65536], [65536, 1]] {
        assert!(count(50., invalid).is_err());
    }
    for voxel_size in [
        0.,
        -1.,
        f32::NAN,
        f32::INFINITY,
        f32::MAX,
        f32::from_bits(1),
    ] {
        assert!(
            RadianceCache::Orca {
                seed_percent: 5.,
                voxel_size
            }
            .for_view(size)
            .is_err()
        );
    }
    for (percent, size) in [(100., size), (99.99, [5, 1]), (0.01, [1, 1])] {
        assert!(orca(percent).frame_seeds(size).unwrap().is_none());
        assert_eq!(orca(percent).for_view(size).unwrap(), RadianceCache::Native);
    }
    assert_eq!(orca(50.).for_view(size).unwrap(), orca(50.));
}

#[test]
fn orca_seed_rows_partition_odd_and_narrow_frames_without_holes() {
    for [w, h] in [
        [1, 101],
        [101, 1],
        [17, 9],
        [9, 17],
        [321, 181],
        [1920, 1080],
    ] {
        for seed_percent in [0.0001, 3., 6.25, 33.33, 50., 99.] {
            let cache = RadianceCache::Orca {
                seed_percent,
                voxel_size: 0.125,
            };
            let seeds = cache.frame_seeds([w, h]).unwrap().unwrap();
            assert_eq!(seeds.scale, 8.);
            let grid = seeds.grid([w, h]);
            let rows = seeds.rows;
            assert_eq!(grid.extent, [seeds.count.div_ceil(rows), rows]);
            if let Some([dx, dy]) = grid.cell {
                assert_eq!([dx * grid.extent[0], dy * rows], [w, h]);
                assert_eq!(grid.extent[0] * rows, seeds.count);
                assert_eq!((w / grid.extent[0]) * (h / rows) * seeds.count, w * h);
            }
            assert!((1..=h).contains(&rows));
            let extra = seeds.count % rows;
            let mut cells = 0;
            for r in 0..rows {
                let columns = seeds.count / rows + ((r + 1) * extra) / rows - (r * extra) / rows;
                assert!((1..=w).contains(&columns));
                assert!(r * h / rows < (r + 1) * h / rows);
                cells += columns;
            }
            assert_eq!(
                cells,
                RadianceCache::orca_seed_count(seed_percent, [w, h]).unwrap()
            );
        }
    }
}
