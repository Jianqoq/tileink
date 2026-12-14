//! Editable local XZ height fields. Elevations are signed centimetres and
//! material / coverage masks are bytes so saved strokes round-trip exactly.
mod mesh;
use anyhow::{Result, ensure};
use glam::Vec2;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Terrain {
    cells: u16,
    metres: u16,
    seed: u32,
    height: Vec<i16>,
    // sand, stone and vegetation density. Meadow occupies the remaining weight.
    masks: Vec<[u8; 3]>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Brush {
    Raise,
    Lower,
    Smooth,
    Meadow,
    Sand,
    Stone,
    Forest,
    Clear,
}
impl Terrain {
    pub fn new(cells: u16, metres: u16, seed: u32) -> Result<Self> {
        ensure!(
            cells.is_power_of_two() && (16..=256).contains(&cells) && (2..=4096).contains(&metres),
            "invalid terrain dimensions"
        );
        let n = (cells as usize + 1).pow(2);
        Ok(Self {
            cells,
            metres,
            seed,
            height: vec![0; n],
            masks: vec![[0; 3]; n],
        })
    }
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.cells.is_power_of_two()
                && (16..=256).contains(&self.cells)
                && (2..=4096).contains(&self.metres),
            "invalid terrain dimensions"
        );
        let n = self.side().pow(2);
        ensure!(
            self.height.len() == n
                && self.masks.len() == n
                && self
                    .masks
                    .iter()
                    .all(|m| u16::from(m[0]) + u16::from(m[1]) <= 255),
            "invalid height or coverage data"
        );
        Ok(())
    }
    pub fn span(&self) -> f32 {
        self.metres as f32
    }
    pub fn side(&self) -> usize {
        self.cells as usize + 1
    }
    fn step(&self) -> f32 {
        self.span() / self.cells as f32
    }
    pub(crate) fn point(&self, x: usize, y: usize) -> Vec2 {
        Vec2::new(x as f32, y as f32) * self.step() - Vec2::splat(self.span() * 0.5)
    }
    pub(crate) fn at(&self, x: usize, y: usize) -> f32 {
        self.height[y * self.side() + x] as f32 * 0.01
    }
    /// Match the diagonal in the rendered mesh. Bilinear interpolation would
    /// place feet and tree roots above steep non-planar quads.
    pub fn elevation(&self, xz: Vec2) -> Option<f32> {
        let uv = (xz + Vec2::splat(self.span() * 0.5)) / self.step();
        if !uv.is_finite() || uv.min_element() < 0. || uv.max_element() > self.cells as f32 {
            return None;
        }
        let x = (uv.x as usize).min(self.side() - 2);
        let z = (uv.y as usize).min(self.side() - 2);
        let u = uv.x - x as f32;
        let v = uv.y - z as f32;
        let a = self.at(x, z);
        let b = self.at(x + 1, z);
        let c = self.at(x, z + 1);
        let d = self.at(x + 1, z + 1);
        Some(if u + v <= 1. {
            a + (b - a) * u + (c - a) * v
        } else {
            d + (c - d) * (1. - u) + (b - d) * (1. - v)
        })
    }
    pub fn generate(&mut self, mut f: impl FnMut(Vec2) -> f32) -> Result<()> {
        let mut heights = Vec::with_capacity(self.height.len());
        for i in 0..self.height.len() {
            let h = f(self.point(i % self.side(), i / self.side())) * 100.;
            ensure!(
                h.is_finite() && (-32768. ..=32767.).contains(&h),
                "height outside centimetre range"
            );
            heights.push(h.round() as i16);
        }
        self.height = heights;
        Ok(())
    }
    pub fn heightmap(
        &mut self,
        image: &image::ImageBuffer<image::Luma<u16>, Vec<u16>>,
        amplitude: f32,
    ) -> Result<()> {
        ensure!(
            image.width() > 1
                && image.height() > 1
                && amplitude.is_finite()
                && (0. ..=327.).contains(&amplitude),
            "invalid heightmap or range"
        );
        let n = self.side() as u32;
        let samples = image::imageops::resize(image, n, n, image::imageops::FilterType::Triangle);
        self.height = samples
            .pixels()
            .map(|p| (p[0] as f32 / 65535. * amplitude * 100.).round() as i16)
            .collect();
        Ok(())
    }
    /// Evaluate against the pre-stroke samples, avoiding directional smoothing
    /// bias. Strength is metres for sculpting and opacity for layer painting.
    pub fn dab(&mut self, at: Vec2, brush: Brush, radius: f32, strength: f32) -> Result<()> {
        ensure!(
            at.is_finite()
                && radius.is_finite()
                && radius > 0.
                && strength.is_finite()
                && (0. ..=32.).contains(&strength),
            "invalid terrain brush"
        );
        let n = self.side();
        let old = (brush == Brush::Smooth).then(|| self.height.clone());
        for i in 0..self.height.len() {
            let (x, z) = (i % n, i / n);
            let t = (1. - self.point(x, z).distance(at) / radius).max(0.);
            if t == 0. {
                continue;
            }
            let weight = t * t * (3. - 2. * t) * strength;
            let amount = weight.min(1.);
            match brush {
                Brush::Raise | Brush::Lower => {
                    let sign = if brush == Brush::Raise { 1. } else { -1. };
                    self.height[i] = (self.height[i] as f32 + sign * weight * 100.).round() as i16;
                }
                Brush::Smooth => {
                    let before = old.as_ref().unwrap();
                    let mut sum = 0.;
                    let mut count = 0.;
                    for j in z.saturating_sub(1)..=(z + 1).min(n - 1) {
                        for k in x.saturating_sub(1)..=(x + 1).min(n - 1) {
                            sum += before[j * n + k] as f32;
                            count += 1.;
                        }
                    }
                    self.height[i] =
                        (before[i] as f32 * (1. - amount) + sum / count * amount).round() as i16;
                }
                Brush::Forest | Brush::Clear => {
                    let d = &mut self.masks[i][2];
                    *d = (*d as f32 * (1. - amount)
                        + if brush == Brush::Forest {
                            255. * amount
                        } else {
                            0.
                        })
                    .round() as u8;
                }
                _ => {
                    let m = &mut self.masks[i];
                    for (j, b) in [Brush::Sand, Brush::Stone].into_iter().enumerate() {
                        m[j] = (m[j] as f32 * (1. - amount)
                            + if brush == b { 255. * amount } else { 0. })
                        .round() as u8;
                    }
                    m[1] = m[1].min(255 - m[0]);
                }
            }
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn height_intersection_and_edge_brush() -> Result<()> {
        let mut t = Terrain::new(16, 16, 5)?;
        t.dab(Vec2::ZERO, Brush::Raise, 1., 2.)?;
        assert_eq!(t.elevation(Vec2::splat(0.25)), Some(1.));
        assert_eq!(t.elevation(Vec2::splat(0.75)), Some(0.));
        assert_eq!(t.elevation(Vec2::splat(8.)), Some(0.));
        assert!(t.elevation(Vec2::splat(-8.1)).is_none());
        t.dab(Vec2::ZERO, Brush::Smooth, 2., 1.)?;
        assert!(t.elevation(Vec2::ZERO).unwrap() < 0.3);
        assert!(t.dab(Vec2::ZERO, Brush::Raise, f32::NAN, 1.).is_err());
        let image = image::ImageBuffer::from_pixel(2, 3, image::Luma([65535u16]));
        t.heightmap(&image, 8.)?;
        assert_eq!(t.elevation(Vec2::ZERO), Some(8.));
        t.masks.pop();
        assert!(t.validate().is_err());
        Ok(())
    }
}
