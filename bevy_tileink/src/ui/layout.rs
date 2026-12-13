use super::{Flow, UiFrame};
use bevy_ecs::entity::Entity;
use glam::Vec2;
use tileink::scene3d::View;

#[derive(Clone, Copy, Debug)]
pub struct Placement {
    pub entity: Entity,
    pub min: Vec2,
    pub extent: Vec2,
    pub scale: f32,
    pub clip_min: Vec2,
    pub clip_max: Vec2,
}
impl Placement {
    pub fn contains(self, p: Vec2) -> bool {
        p.cmpge(self.clip_min).all() && p.cmplt(self.clip_max).all()
    }
    pub(super) fn normalized(mut self, size: Vec2) -> Self {
        self.clip_min /= size;
        self.clip_max /= size;
        self
    }
}
impl UiFrame {
    /// Billboards use the actual view projection. They keep their world
    /// height and always face the camera. HUD anchors use display pixels.
    pub fn layout(&self, size: Vec2, view: View) -> Vec<Placement> {
        let mut out = Vec::with_capacity(self.nodes.len());
        if !size.is_finite() || size.min_element() <= 0. {
            return out;
        }
        let Some(roots) = self.children.get(&None) else {
            return out;
        };
        let focal = 0.5 * size.y / (view.vertical_fov * 0.5).tan();
        let mut work = Vec::new();
        for &entity in roots.iter().rev() {
            let item = &self.nodes[&entity];
            let node = &item.node;
            let (anchor, scale) = if node.world_space {
                let p = view.camera.transform_point3(item.world);
                if !p.is_finite() || -p.z < view.near || -p.z > view.far {
                    continue;
                }
                let pixels = focal / -p.z;
                (
                    0.5 * size + Vec2::new(p.x, -p.y) * pixels,
                    pixels / node.pixels_per_unit,
                )
            } else {
                (Vec2::from(node.anchor) * size, 1.)
            };
            let extent = Vec2::from(node.size) * scale + Vec2::from(node.stretch) * size;
            let min = anchor + Vec2::from(node.offset) * scale - Vec2::from(node.pivot) * extent;
            work.push(Placement {
                entity,
                min,
                extent,
                scale,
                clip_min: Vec2::ZERO,
                clip_max: size,
            });
        }
        while let Some(mut p) = work.pop() {
            if !p.min.is_finite() || !p.extent.is_finite() || p.extent.min_element() <= 0. {
                continue;
            }
            p.clip_min = p.clip_min.max(p.min);
            p.clip_max = p.clip_max.min(p.min + p.extent);
            if p.clip_min.cmpge(p.clip_max).any() {
                continue;
            }
            out.push(p);
            let Some(group) = self.children.get(&Some(p.entity)) else {
                continue;
            };
            let parent = &self.nodes[&p.entity].node;
            let padding = Vec2::splat(parent.padding * p.scale);
            let inner = (p.extent - 2. * padding).max(Vec2::ZERO);
            let mut cursor = 0.;
            let start = work.len();
            for &entity in group {
                let child = &self.nodes[&entity].node;
                let extent = Vec2::from(child.size) * p.scale + Vec2::from(child.stretch) * inner;
                let mut pos = Vec2::from(child.anchor) * inner - Vec2::from(child.pivot) * extent;
                if parent.children != Flow::Overlay {
                    let axis = usize::from(parent.children == Flow::Column);
                    pos[axis] = cursor;
                    cursor += extent[axis].max(0.) + parent.gap * p.scale;
                }
                let min = p.min + padding + pos + Vec2::from(child.offset) * p.scale;
                work.push(Placement {
                    entity,
                    min,
                    extent,
                    ..p
                });
            }
            work[start..].reverse();
        }
        out
    }
}
