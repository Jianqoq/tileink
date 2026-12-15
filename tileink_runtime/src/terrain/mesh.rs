//! 16-cell chunks let the existing screen-error LOD path select a level
//! per patch. Shared border positions and full-grid normals prevent seams.
//! Material masks are baked into clamp-to-edge base and roughness textures.
use super::Terrain;
use crate::asset::{Attributes, Material, Model, Primitive};
use anyhow::Result;
use glam::{Vec2, Vec3};
use image::{Rgba, RgbaImage};
use tileink::scene3d::{
    AddressMode, Vertex,
    pbr::{Map, Slot},
};
const PATCH: usize = 16;
fn random(mut v: u32) -> f32 {
    v ^= v >> 16;
    v = v.wrapping_mul(0x7feb352d);
    v ^= v >> 15;
    v = v.wrapping_mul(0x846ca68b);
    v ^= v >> 16;
    (v >> 8) as f32 / 16777216.
}
impl Terrain {
    pub fn model(&self) -> Result<Model> {
        self.validate()?;
        Ok(self.build())
    }
    pub(crate) fn build(&self) -> Model {
        let n = self.side() as u32;
        let mut color = RgbaImage::from_pixel(n + 4, n, Rgba([255; 4]));
        let mut surface = RgbaImage::from_pixel(n + 4, n, Rgba([255, 216, 0, 255]));
        for (i, &[sand, rock, _]) in self.masks.iter().enumerate() {
            let x = i as u32 % n;
            let y = i as u32 / n;
            let a = sand as f32 / 255.;
            let b = rock as f32 / 255.;
            let mix =
                |grass: f32, soil: f32, stone: f32| grass * (1. - a - b) + soil * a + stone * b;
            let tint = 0.94 + random(i as u32 ^ self.seed) * 0.1;
            let srgb = |g, s, r| {
                let v: f32 = mix(g, s, r) * tint;
                ((1.055 * v.max(0.).powf(1. / 2.4) - 0.055) * 255.).round() as u8
            };
            color.put_pixel(
                x,
                y,
                Rgba([
                    srgb(0.12, 0.67, 0.24),
                    srgb(0.39, 0.43, 0.27),
                    srgb(0.19, 0.17, 0.34),
                    255,
                ]),
            );
            surface.put_pixel(x, y, Rgba([255, mix(225., 201., 142.) as u8, 0, 255]));
        }
        let mut material = Material {
            color: [1.; 4],
            roughness: 1.,
            metallic: 0.,
            double_sided: true,
            ..Default::default()
        };
        for (image, slot) in [Slot::Base, Slot::Surface].into_iter().enumerate() {
            material.maps[slot as usize] = Some(Map {
                image,
                uv: 0,
                address: [AddressMode::Clamp; 2],
                nearest: false,
                minification: Default::default(),
                offset: [0.; 2],
                scale: [1.; 2],
                rotation: 0.,
            });
        }
        let mut model = Model {
            name: "Terrain".into(),
            material_names: vec!["Grass · sand · granite".into()],
            materials: vec![material],
            images: vec![color.into(), surface.into()],
            ..Default::default()
        };
        for z in (0..n as usize - 1).step_by(PATCH) {
            for x in (0..n as usize - 1).step_by(PATCH) {
                model.primitives.push(self.patch(x, z));
            }
        }
        model
    }
    fn patch(&self, x0: usize, z0: usize) -> Primitive {
        let n = self.side();
        let mut p = Primitive {
            vertices: vec![],
            indices: vec![],
            material: 0,
            attributes: vec![],
            colors: vec![],
            variants: vec![],
            bind: None,
            lods: Vec::new(),
        };
        for z in z0..=z0 + PATCH {
            for x in x0..=x0 + PATCH {
                let a = x.saturating_sub(1);
                let b = (x + 1).min(n - 1);
                let c = z.saturating_sub(1);
                let d = (z + 1).min(n - 1);
                let normal = Vec3::new(
                    (self.at(a, z) - self.at(b, z)) / (b - a) as f32,
                    self.step(),
                    (self.at(x, c) - self.at(x, d)) / (d - c) as f32,
                )
                .normalize();
                let pos = self.point(x, z);
                let uv = [
                    (x as f32 + 0.5) / (n + 4) as f32,
                    (z as f32 + 0.5) / n as f32,
                ];
                p.vertices.push(Vertex {
                    position: [pos.x, self.at(x, z), pos.y],
                    normal: normal.into(),
                    uv,
                });
                p.attributes.push(Attributes {
                    color: [1.; 4],
                    ..Default::default()
                });
            }
        }
        let stride = (PATCH + 1) as u32;
        for z in 0..PATCH {
            for x in 0..PATCH {
                let j = (z * (PATCH + 1) + x) as u32;
                p.indices
                    .extend([j, j + stride, j + 1, j + 1, j + stride, j + stride + 1]);
                let i = (z0 + z) * n + x0 + x;
                let key = (i as u32).wrapping_mul(7) ^ self.seed;
                if random(key) >= self.masks[i][2] as f32 / 255. * 0.34 {
                    continue;
                }
                let pos = self.point(x0 + x, z0 + z)
                    + self.step()
                        * (Vec2::splat(0.14) + Vec2::new(random(key ^ 1), random(key ^ 2)) * 0.72);
                let base = Vec3::new(pos.x, self.elevation(pos).unwrap(), pos.y);
                let size = self.step() * (0.8 + random(key ^ 3) * 1.45);
                tree(&mut p, base, size, random(key ^ 4));
            }
        }
        p
    }
}
fn tree(p: &mut Primitive, base: Vec3, h: f32, hue: f32) {
    let green = [0.045 + hue * 0.06, 0.23 + hue * 0.17, 0.145, 1.];
    for (start, top, radius, color) in [
        (0., 0.56, 0.08, [0.22, 0.11, 0.05, 1.]),
        (0.21, 0.8, 0.33, green),
        (0.49, 1., 0.25, green),
    ] {
        let ring = |k: usize| {
            let (s, c) = (std::f32::consts::TAU * k as f32 / 6.).sin_cos();
            base + Vec3::new(c * radius, start, s * radius) * h
        };
        for k in 0..6 {
            let a = ring(k);
            let b = base + Vec3::Y * h * top;
            let c = ring((k + 1) % 6);
            let normal = (b - a).cross(c - a).normalize();
            for pos in [a, b, c] {
                p.indices.push(p.vertices.len() as u32);
                p.vertices.push(Vertex {
                    position: pos.into(),
                    normal: normal.into(),
                    uv: [1., 0.5],
                });
                p.attributes.push(Attributes {
                    color,
                    ..Default::default()
                });
            }
        }
    }
}
#[test]
fn patch_edges_and_scatter_are_deterministic() -> Result<()> {
    use super::Brush;
    let mut t = Terrain::new(32, 16, 92)?;
    t.generate(|p| p.x.sin() + p.y.cos())?;
    let before = t.model()?;
    t.dab(Vec2::ZERO, Brush::Sand, 7., 0.9)?;
    t.dab(Vec2::ZERO, Brush::Forest, 7., 1.)?;
    let after = t.model()?;
    let repeat = t.model()?;
    assert_ne!(before.images, after.images);
    assert_eq!(after.primitives.len(), 4);
    assert!(after.primitives[0].indices.len() > PATCH * PATCH * 6);
    assert_eq!(after.primitives[0].indices, repeat.primitives[0].indices);
    for i in 0..=PATCH {
        let a = after.primitives[0].vertices[i * (PATCH + 1) + PATCH];
        let b = after.primitives[1].vertices[i * (PATCH + 1)];
        assert_eq!(a.position, b.position);
        assert_eq!(a.normal, b.normal);
    }
    Ok(())
}
