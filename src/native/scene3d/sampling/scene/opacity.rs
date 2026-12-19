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
}
impl PartialEq for Opacity {
    fn eq(&self, other: &Self) -> bool {
        self.rows == other.rows
            && self.images.len() == other.images.len()
            && self
                .images
                .iter()
                .zip(&other.images)
                .all(|(a, b)| Rc::ptr_eq(&a.state, &b.state))
    }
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
        let [x, _, w, h] = row[1];
        // Material::encode packs U + 3*V + 9*nearest + 18*minification.
        // Coverage always uses mip zero. Repeat on both axes gives 1 + 3.
        row[0][2] == 1.
            && x < 16384.
            && (w as u32).is_power_of_two()
            && (h as u32).is_power_of_two()
            && row[2] == [0., 0., 1., 0.]
            && row[3][..3] == [1., 1., 0.]
            && (row[3][3] as u32) % 18 == 4
    }

    pub fn index(&self, i: usize) -> u32 {
        self.indices.get(i).copied().unwrap_or_default()
    }
    pub fn new(scene: &pbr::Scene<'_>, blend: f32) -> Result<Self> {
        if !(0.0..=1.0).contains(&blend) {
            return Err(invalid("invalid ray blend cutoff"));
        }
        let mut out = Self::default();
        for (i, m) in scene.materials.iter().enumerate() {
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
        Ok(out)
    }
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
