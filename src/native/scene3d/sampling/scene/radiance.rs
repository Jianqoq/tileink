//! Frame-local indirect light sharing. No temporal history or external SDK.
use super::{Result, invalid};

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
}
#[derive(Clone, Copy)]
pub(super) struct FrameSeeds {
    pub count: u32,
    pub rows: u32,
    pub scale: f32,
}

// The kernel key depends only on work coverage and uniformity. Two
// different percentages can share a pipeline when their dispatches match.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct SeedGrid {
    pub extent: [u32; 2],
    pub cell: Option<[u32; 2]>,
}
impl FrameSeeds {
    pub fn grid(self, [w, h]: [u32; 2]) -> SeedGrid {
        let cols = self.count.div_ceil(self.rows);
        SeedGrid {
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
        let Self::Orca {
            voxel_size,
            seed_percent,
        } = self
        else {
            return Ok(None);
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
            return Ok(None);
        }
        // Each row has floor(count/rows) or ceil(count/rows) nonempty
        // horizontal cells. Integer partitions give exactly count distinct seeds.
        let rows = ((f64::from(h) * f64::from(count) / f64::from(w))
            .sqrt()
            .round() as u32)
            .clamp(count.div_ceil(w), count.min(h));
        Ok(Some(FrameSeeds { count, rows, scale }))
    }

    pub(in crate::native::scene3d) fn for_view(self, size: [u32; 2]) -> Result<Self> {
        // A full seed budget performs exactly the Native calculation. Reusing
        // the canonical settings avoids a pointless viewport/history reset.
        if matches!(self, Self::Orca { .. }) && self.frame_seeds(size)?.is_none() {
            return Ok(Self::Native);
        }
        Ok(self)
    }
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
