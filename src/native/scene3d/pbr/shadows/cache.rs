//! Retain the atlas only for identical light projections and caster data.
//! Weak identities prevent allocator reuse from impersonating an old mesh.
//! Deformed streams and GPU-selected LOD can change without changing a
//! resource handle, so those frames always redraw.
use super::super::{Draw, Row, Scene, graphics, rig::ShadowAtlas};
use crate::native::{runtime::texture::State, scene3d::Geometry};
use glam::Mat4;
use std::rc::{Rc, Weak};

struct Caster {
    mesh: Weak<graphics::Geometry>,
    model: Mat4,
    two_sided: bool,
    mask: Option<(Weak<State>, Box<Row>)>,
}
impl PartialEq for Caster {
    fn eq(&self, other: &Self) -> bool {
        self.mesh.ptr_eq(&other.mesh)
            && self.model == other.model
            && self.two_sided == other.two_sided
            && match (&self.mask, &other.mask) {
                (None, None) => true,
                (Some((a, ma)), Some((b, mb))) => a.ptr_eq(b) && ma == mb,
                _ => false,
            }
    }
}
#[derive(PartialEq)]
pub(in crate::native::scene3d::pbr) struct Snapshot {
    light: Vec<Mat4>,
    grid: f32,
    tile: f32,
    depth: [f32; 2],
    indirect: bool,
    casters: Vec<Caster>,
}
impl Snapshot {
    pub(in crate::native::scene3d::pbr) fn capture(
        scene: &Scene<'_>,
        draws: &[Draw<'_>],
        table: &[Row],
        atlas: Option<&ShadowAtlas>,
        shadow: Mat4,
        indirect: bool,
    ) -> Option<Self> {
        let mut casters = Vec::with_capacity(draws.len());
        for draw in draws {
            let material = &scene.materials[draw.index];
            if material.blend || material.transmission > 0. {
                continue;
            }
            if draw.stream.is_some() {
                return None;
            }
            let mesh = match &draw.mesh.geometry {
                Geometry::Fixed(g) => g,
                #[cfg(any(feature = "dx12", feature = "vulkan"))]
                Geometry::Streamed(s) => &s.proxy,
            };
            casters.push(Caster {
                mesh: Rc::downgrade(mesh),
                model: draw.model,
                two_sided: material.double_sided,
                mask: material.cutoff.map(|_| {
                    (
                        Rc::downgrade(&scene.atlas.at(draw.atlas).image.state),
                        Box::new(table[draw.index + 1]),
                    )
                }),
            });
        }
        let header = &table[0];
        Some(Self {
            casters,
            indirect,
            light: atlas.map_or_else(|| vec![shadow], |m| m.clip.clone()),
            grid: header[83][0],
            tile: header[92][0],
            depth: [header[101][0], header[101][1]],
        })
    }
}
