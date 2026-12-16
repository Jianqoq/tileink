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
