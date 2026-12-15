//! Retain the atlas only for identical light projections and caster data.
//! Weak identities prevent allocator reuse from impersonating an old mesh.
//! A pose can change without changing its resource handle. Invalidate
//! both evaluated envelopes every frame and retain unrelated tiles.
use super::super::{Draw, Row, Scene, graphics, rig::ShadowAtlas};
use crate::native::{runtime::texture::State, scene3d::Geometry};
use glam::Mat4;
use std::rc::{Rc, Weak};

struct Caster {
    mesh: Weak<graphics::Geometry>,
    bounds: super::super::super::visibility::Bounds,
    model: Mat4,
    two_sided: bool,
    posed: bool,
    mask: Option<(Weak<State>, Box<Row>)>,
}
impl PartialEq for Caster {
    fn eq(&self, other: &Self) -> bool {
        self.posed == other.posed
            && self.mesh.ptr_eq(&other.mesh)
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
            let posed = draw.stream.is_some();
            let bounds = if posed {
                draw.pose_bounds?
            } else {
                draw.mesh.bounds
            };
            let mesh = match &draw.mesh.geometry {
                Geometry::Fixed(g) => g,
                #[cfg(any(feature = "dx12", feature = "vulkan"))]
                Geometry::Streamed(s) => &s.proxy,
            };
            casters.push(Caster {
                mesh: Rc::downgrade(mesh),
                bounds,
                posed,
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

impl Snapshot {
    pub(in crate::native::scene3d::pbr) fn reusable(&self, old: &Self) -> bool {
        self == old && !self.casters.iter().any(|c| c.posed)
    }
    /// Projection changes dirty only their physical slot. For rigid edits,
    /// test both old and new bounds to erase the previous silhouette too.
    pub(in crate::native::scene3d::pbr) fn invalidate(&self, old: &Self, map: &mut ShadowAtlas) {
        if self.grid != old.grid
            || self.tile != old.tile
            || self.depth != old.depth
            || self.indirect != old.indirect
        {
            return;
        }
        // Compare casters once. A single animated character in a static world
        // should not rescan every material and transform for every cached page.
        let mut changed = Vec::new();
        for i in 0..self.casters.len().max(old.casters.len()) {
            let a = old.casters.get(i);
            let b = self.casters.get(i);
            if a != b || a.is_some_and(|c| c.posed) {
                changed.extend(a);
                changed.extend(b);
            }
        }
        for (tile, dirty) in map.redraw.iter_mut().enumerate() {
            let matrix = self.light[tile];
            if old.light.get(tile) != Some(&matrix) {
                continue;
            }
            *dirty = changed.iter().any(|c| !c.bounds.outside(matrix * c.model));
        }
    }
}

#[cfg(any(feature = "dx12", feature = "vulkan"))]
impl ShadowAtlas {
    // Resolve only changed rectangles from the graphics surface already
    // owned by the atlas. Merge adjacent tiles on the same scanline.
    pub(in crate::native::scene3d::pbr) fn regions(&self, grid: u32, tile: u32) -> Vec<[u32; 4]> {
        let mut regions: Vec<[u32; 4]> = Vec::new();
        if self.redraw.iter().all(|&b| b) {
            return regions;
        }
        for (id, _) in self.redraw.iter().enumerate().filter(|(_, b)| **b) {
            let x = id as u32 % grid * tile;
            let y = id as u32 / grid * tile;
            if let Some(last) = regions.last_mut()
                && last[1] == y
                && last[0] + last[2] == x
            {
                last[2] += tile;
            } else {
                regions.push([x, y, tile, tile]);
            }
        }
        regions
    }
}
