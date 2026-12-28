//! Closest hits use a cutoff, segments use accumulated transmittance. Keep maps resident in
//! the draw atlas and index only alpha-tested materials from the query table.
use super::super::super::pbr;
use super::{Result, invalid};
use crate::NativeTexture;
#[cfg(any(feature = "dx12", feature = "vulkan"))]
use crate::native::runtime::ray::opacity::charts::{AlphaTest, Charts};
use std::rc::Rc;

#[cfg(any(feature = "dx12", feature = "vulkan"))]
struct UvBinding {
    slot: usize,
    offset: u32,
    charts: Rc<Charts>,
}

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
    block_tests: std::collections::HashMap<u32, AlphaTest>,
    // Derived on structural builds. Material equality alone is sufficient
    // for a transform edit, but reusing object storage also requires the
    // same mesh bindings and the same offsets in its immutable tail.
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    uv_bindings: Vec<UvBinding>,
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    alpha_bounds: Option<Rc<crate::native::runtime::ray::opacity::AlphaBounds>>,
    // Derived from the immutable source image and rectangle. A changed
    // opacity table gets a fresh cache, pose updates keep the same one.
    taps: std::cell::OnceCell<NativeTexture>,
}
impl PartialEq for Opacity {
    fn eq(&self, other: &Self) -> bool {
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        if self.block_tests != other.block_tests {
            return false;
        }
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
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub(super) fn bind_uvs(&mut self, slots: std::collections::BTreeMap<usize, &Rc<Charts>>) {
        let rows = slots.values().map(|c| c.rows()).sum::<usize>();
        let triangles = slots.values().map(|c| c.triangles()).sum::<usize>();
        // The whole scene must amortize the table to at most one UV per
        // triangle. Keep even the last byte address within the shader ABI.
        let start = self.rows.len() + 1;
        if rows > triangles / 2 || start + rows + 5 * super::EXACT > u32::MAX as usize / 16 {
            return;
        }
        let mut offset = start;
        for (slot, charts) in slots {
            self.uv_bindings.push(UvBinding {
                slot,
                offset: offset as u32,
                charts: Rc::clone(charts),
            });
            offset += charts.rows();
        }
    }

    // Object row zero is shared by a fresh build and all in-place slot edits.
    // A chart address and a packed corner code occupy the same word in row 4.
    pub(super) fn object_header(&self, count: usize, endpoints: u32, capacity: usize) -> [f32; 4] {
        [
            count as f32,
            endpoints as f32,
            f32::from_bits((5 * capacity) as u32),
            f32::from(self.has_uv_table()),
        ]
    }

    pub(super) const fn has_uv_table(&self) -> bool {
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        {
            !self.uv_bindings.is_empty()
        }
        #[cfg(feature = "metal")]
        {
            false
        }
    }

    pub(super) fn uv_word(&self, slot: usize, pattern: u32) -> u32 {
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        if let Ok(i) = self.uv_bindings.binary_search_by_key(&slot, |b| b.slot) {
            return self.uv_bindings[i].offset;
        }
        #[cfg(feature = "metal")]
        let _ = slot;
        pattern
    }

    pub(super) fn same_storage(&self, other: &Self) -> bool {
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        if self.uv_bindings.len() != other.uv_bindings.len()
            || self
                .uv_bindings
                .iter()
                .zip(&other.uv_bindings)
                .any(|(a, b)| {
                    a.slot != b.slot || a.offset != b.offset || !Rc::ptr_eq(&a.charts, &b.charts)
                })
        {
            return false;
        }
        self == other
    }

    pub(super) fn append(&self, data: &mut Vec<[f32; 4]>) {
        data.extend(&self.rows);
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        for binding in &self.uv_bindings {
            binding.charts.append(data);
        }
    }

    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub(super) fn block_test(&self, alpha: u32) -> Option<&AlphaTest> {
        self.block_tests.get(&alpha)
    }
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

    /// One complete, clamped nearest page. The vertex alpha is still
    /// interpolated. Both the cutoff and the page can change on reload.
    pub(super) fn point_cutouts(&self) -> bool {
        let [image] = self.images.as_slice() else {
            return false;
        };
        let [w, h] = image.size;
        self.rows.first_chunk::<5>().is_some_and(|first| {
            first[0][2..] == [1., 0.]
                && first[1] == [0., 0., w as f32, h as f32]
                && super::material::repeat_uv(first[1], first[2], first[3])
                && (first[3][3] as u32 % 18) == 9
                && self.rows.as_chunks::<5>().0.iter().all(|r| r == first)
        })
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
            && scene.materials.iter().any(|m| {
                m.exclude_from_nee || closed(m) || m.ray_visibility != pbr::RayVisibility::All
            })
        {
            out.transport_masks = scene
                .materials
                .iter()
                .map(|m| {
                    use pbr::RayVisibility;
                    if m.ray_visibility == RayVisibility::CameraOnly {
                        return super::CAMERA_MASK;
                    }
                    let camera = if m.ray_visibility == RayVisibility::Secondary {
                        0
                    } else {
                        super::CAMERA_MASK
                    };
                    camera
                        | super::SECONDARY_MASK
                        | if closed(m) { super::INTERIOR_MASK } else { 0 }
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
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            if let Some(record) = out.rows.last_chunk::<5>()
                && record[0][2] > 0.
                && record[0][3] == 0.
            {
                let test = if block_cutout(record) {
                    scene
                        .atlas
                        .block_bounds(i, m)
                        .and_then(|b| AlphaTest::new(b, m.color[3], cutoff))
                } else if super::material::repeat_uv(record[1], record[2], record[3])
                    && (record[3][3] as u32 & 255) % 18 == 9
                {
                    scene
                        .atlas
                        .point_coverage(i, m)
                        .and_then(|b| AlphaTest::nearest(b, m.color[3], cutoff))
                } else {
                    None
                };
                if let Some(test) = test {
                    out.block_tests.insert(out.indices[i], test);
                }
            }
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

#[cfg(any(feature = "dx12", feature = "vulkan"))]
#[test]
fn cutout_map_packed_uvs_follow_slots_and_invalidate_stale_storage() {
    let faces = [[0, 1, 2], [2, 1, 0]].repeat(17);
    let coords = [[-0., 3.], [0.125, 0.25], [-0.75, 1.75]];
    let source = |tris: &[[u32; 3]], shift: usize| {
        Rc::new(Charts::collect(tris, 32, |i| coords[(i as usize + shift) % 3]).unwrap())
    };
    let a = source(&faces, 0);
    let b = source(&faces[..33], 1);
    let table = |second: &Rc<Charts>| {
        let mut opacity = Opacity {
            rows: vec![[0.; 4]; 5],
            block_cutouts: true,
            ..Default::default()
        };
        opacity.bind_uvs([(19, second), (2, &a)].into());
        opacity
    };
    let opacity = table(&b);
    assert!(opacity.has_uv_table());
    let header = opacity.object_header(4, 2, 8);
    assert_eq!(header[2].to_bits(), 40);
    assert_eq!(header[3], 1.);
    assert!(opacity.same_storage(&table(&b)));
    // Equal row counts and cutoffs do not imply equal corner data.
    assert!(!opacity.same_storage(&table(&source(&faces[..33], 2))));
    assert_eq!(opacity.uv_word(3, 1234), 1234);
    let mut packed = vec![[0.; 4]; 16];
    opacity.append(&mut packed);
    let words: &[u32] = bytemuck::cast_slice(&packed);
    for (slot, count, shift) in [(2, 34, 0), (19, 33, 1)] {
        let start = 15 + opacity.uv_word(slot, 0) as usize;
        assert!(start >= 21);
        for (prim, tri) in faces[..count].iter().enumerate() {
            let pair = words[start * 4 + prim / 2];
            let chart = (pair >> (16 * (prim & 1))) & 65535;
            let row = start + count.div_ceil(8) + 2 * chart as usize;
            let expected = tri.map(|i| coords[(i as usize + shift) % 3].map(f32::to_bits));
            assert_eq!(&words[row * 4..row * 4 + 6], expected.as_flattened());
        }
    }
    // Charting a mesh with no reuse would cost more than reading a UV.
    let mut dense = Opacity::default();
    dense.bind_uvs([(0, &source(&faces[..2], 0))].into());
    assert!(!dense.has_uv_table());
    assert_eq!(dense.object_header(4, 2, 8)[3], 0.);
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
