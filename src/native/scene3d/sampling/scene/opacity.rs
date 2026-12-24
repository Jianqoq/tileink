//! Closest hits use a cutoff, segments use accumulated transmittance. Keep maps resident in
//! the draw atlas and index only alpha-tested materials from the query table.
use super::super::super::pbr;
use super::{Result, invalid};
use crate::NativeTexture;
use std::rc::Rc;
#[derive(Default)]
pub(super) struct Opacity {
    pub rows: Vec<[f32; 4]>,
    pub images: Vec<NativeTexture>,
    indices: Vec<u32>,
    pub excluded: Vec<bool>,
    // One byte per material. A change updates all affected TLAS placements,
    // including multiple instances of the same BLAS.
    pub transport_masks: Vec<u8>,
    /// Every mask is a hard cutoff on a repeating 4x4 block texture.
    /// This proof only changes when the opacity table changes.
    pub block_cutouts: bool,
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    alpha_bounds: Option<Rc<crate::native::runtime::ray::opacity::AlphaBounds>>,
    // Derived from the immutable source image and rectangle. A changed
    // opacity table gets a fresh cache, pose updates keep the same one.
    taps: std::cell::OnceCell<NativeTexture>,
}
impl PartialEq for Opacity {
    fn eq(&self, other: &Self) -> bool {
        self.excluded == other.excluded
            && self.indices == other.indices
            && self.transport_masks == other.transport_masks
            && self.rows == other.rows
            && self.images.len() == other.images.len()
            && self
                .images
                .iter()
                .zip(&other.images)
                .all(|(a, b)| Rc::ptr_eq(&a.state, &b.state))
    }
}
// The table stores block dimensions and blocks per row independently
// of the scanline stride of the full mip chain. UV transforms, vertex
// opacity and coordinate sets remain dynamic.
fn block_cutout([mask, rect, tr, cfg, blocks]: &[[f32; 4]; 5]) -> bool {
    mask[2] > 0.
        && mask[3] == 0.
        && (16384.0..16392.0).contains(&rect[0])
        && (rect[2] as u32).is_power_of_two()
        && (rect[3] as u32).is_power_of_two()
        && super::material::plain_repeat(*tr, *cfg)
        && blocks[..2] == [4., 4.]
        && (blocks[2] as u32).is_power_of_two()
}

fn closed(m: &pbr::Material) -> bool {
    m.thickness > 0. && !m.open_interface
}

impl Opacity {
    /// A single regular atlas with repeating power-of-two masks can use
    /// integer wrapping and a fixed descriptor for all candidate hits.
    pub fn repeat_bilinear(&self) -> bool {
        self.images.len() == 1
            && self.images[0].size[0].is_power_of_two()
            && self
                .rows
                .as_chunks::<5>()
                .0
                .iter()
                .all(Self::regular_repeat)
    }

    fn regular_repeat(row: &[[f32; 4]; 5]) -> bool {
        // Material::encode packs U + 3*V + 9*nearest + 18*minification.
        // Coverage always uses mip zero. Repeat on both axes gives 1 + 3.
        row[0][2] == 1.
            && (row[1][2] as u32).is_power_of_two()
            && (row[1][3] as u32).is_power_of_two()
            && super::material::repeat_uv(row[1], row[2], row[3])
            && (row[3][3] as u32) % 18 == 4
    }

    /// One five-vector record for the entire scene. Unmasked instances
    /// still have offset zero. A blend record requires fractional shadows.
    pub fn single_cutout(&self) -> bool {
        self.rows.len() == 5 && self.rows[0][3] == 0.
    }

    /// Resolve the common mask only on a structural build, never on a pose refit.
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub(super) fn transparent_tiles(
        &self,
        partial: bool,
    ) -> Option<crate::native::runtime::ray::opacity::Tiles> {
        let bounds = self.alpha_bounds.as_ref()?;
        if !partial {
            // A shared alpha bound is only set for strictly positive cutoffs.
            return bounds.zero_tiles();
        }
        bounds.transparent_tiles(
            self.rows
                .as_chunks::<5>()
                .0
                .iter()
                .map(|r| [r[0][0], r[0][1]]),
        )
    }

    pub fn taps(&self) -> Option<&NativeTexture> {
        self.taps.get()
    }

    /// Build only for a single shared repeating mask. Each destination
    /// pixel stores the exact four level-zero neighbours, including seams.
    pub fn prepare_taps(&self) -> Result<Option<&NativeTexture>> {
        if let Some(t) = self.taps() {
            return Ok(Some(t));
        }
        let Some(rect) = self.rows.get(1) else {
            return Ok(None);
        };
        if !self.repeat_bilinear() || self.rows.as_chunks::<5>().0.iter().any(|r| r[1] != *rect) {
            return Ok(None);
        }
        let image = super::alpha_pack::build(&self.images[0], rect.map(|x| x as u32))?;
        let _ = self.taps.set(image);
        Ok(self.taps())
    }

    pub fn index(&self, i: usize) -> u32 {
        self.indices.get(i).copied().unwrap_or_default()
    }
    pub fn new(scene: &pbr::Scene<'_>, blend: f32, transport: bool) -> Result<Self> {
        if !(0.0..=1.0).contains(&blend) {
            return Err(invalid("invalid ray blend cutoff"));
        }
        let mut out = Self::default();
        if transport
            && scene
                .materials
                .iter()
                .any(|m| m.exclude_from_nee || closed(m))
        {
            out.transport_masks = scene
                .materials
                .iter()
                .map(|m| {
                    1 | if closed(m) { super::INTERIOR_MASK } else { 0 }
                        | if m.exclude_from_nee {
                            0
                        } else {
                            super::DIRECT_MASK
                        }
                })
                .collect();
        }
        for (i, m) in scene.materials.iter().enumerate() {
            if m.exclude_from_nee {
                out.excluded.resize(i + 1, false);
                out.excluded[i] = true;
            }
            let Some(cutoff) = m.cutoff.or_else(|| m.blend.then_some(blend)) else {
                continue;
            };
            if !(0.0..=1.0).contains(&cutoff) || !(0.0..=1.0).contains(&m.color[3]) {
                return Err(invalid("invalid query opacity"));
            }
            let (rows, map) = scene.atlas.opacity(i, m)?;
            let texture = map.map_or(0, |tex| {
                if let Some(slot) = out
                    .images
                    .iter()
                    .position(|v| Rc::ptr_eq(&v.state, &tex.state))
                {
                    slot + 1
                } else {
                    out.images.push(tex.clone());
                    out.images.len()
                }
            });
            if texture > 14 {
                return Err(invalid("too many distinct alpha atlas pages for t16..t29"));
            }
            out.indices.resize(i + 1, 0);
            out.indices[i] = 1 + out.rows.len() as u32;
            out.rows.push([
                m.color[3],
                cutoff,
                texture as f32,
                f32::from(m.blend && m.cutoff.is_none()),
            ]);
            out.rows.extend(rows);
        }
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        if let Some(index) = out.indices.iter().position(|&i| i != 0)
            && out.repeat_bilinear()
            && out
                .rows
                .as_chunks::<5>()
                .0
                .iter()
                .all(|row| row[0][1] > 0. && row[0][3] == 0. && row[1] == out.rows[1])
        {
            out.alpha_bounds = scene.atlas.alpha_bounds(index, &scene.materials[index]);
        }
        out.block_cutouts =
            !out.rows.is_empty() && out.rows.as_chunks::<5>().0.iter().all(block_cutout);
        Ok(out)
    }
}

#[test]
fn core_repeat_cutouts_require_binary_coverage_and_power_of_two_periods() {
    let mask = [
        [0.7, 0.4, 1., 0.],
        [16384., 33., 128., 256.],
        [0., 0., 1., 0.],
        [1., 1., 0., 22.],
        [4., 4., 4096., 0.],
    ];
    assert!(block_cutout(&mask));
    for (row, col, value) in [
        (0, 2, 0.),
        (0, 3, 1.),
        (1, 0, 16392.),
        (1, 2, 127.),
        (1, 3, 240.),
        (2, 1, -0.5),
        (3, 2, 1.),
        (3, 3, 21.),
        (4, 1, 8.),
        (4, 2, 65.),
    ] {
        let mut changed = mask;
        changed[row][col] = value;
        assert!(!block_cutout(&changed));
    }
}

#[test]
fn shared_cutout_requires_one_binary_record() {
    let mut opacity = Opacity::default();
    assert!(!opacity.single_cutout());
    opacity.rows.resize(5, [0.; 4]);
    opacity.rows[0] = [0.8, 0.5, 1., 0.];
    assert!(opacity.single_cutout());
    opacity.rows[0][3] = 1.;
    assert!(!opacity.single_cutout());
    opacity.rows[0][3] = 0.;
    opacity.rows.extend_from_within(..);
    opacity.rows[5][1] = 0.3;
    assert!(!opacity.single_cutout());
}

#[test]
fn integer_wrapping_requires_an_untransformed_regular_mask() {
    let valid = [
        [0.8, 0.5, 1., 1.],
        [7., 3., 256., 512.],
        [0., 0., 1., 0.],
        [1., 1., 0., 4. + 18.],
        [0.; 4],
    ];
    assert!(Opacity::regular_repeat(&valid));
    for (row, column, value) in [
        (0, 2, 0.),     // no image
        (1, 0, 16384.), // block compressed
        (1, 2, 255.),
        (1, 3, 511.),
        (2, 1, 0.25),
        (2, 2, -1.),
        (3, 0, 2.),
        (3, 2, 1.),  // UV1
        (3, 3, 3.),  // clamp U
        (3, 3, 13.), // nearest
    ] {
        let mut other = valid;
        other[row][column] = value;
        assert!(!Opacity::regular_repeat(&other));
    }
}
