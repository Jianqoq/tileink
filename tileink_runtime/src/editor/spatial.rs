//! Geometry queries share the same Bevy hierarchy and world matrices as
//! the Tileink draw list. Ray intersections use the unscaled ray parameter.
use crate::studio::Studio;
use glam::{Mat4, Vec2, Vec3};

impl Studio {
    pub(crate) fn scene_bounds(
        &self,
        world: &[Mat4],
        selected: Option<usize>,
    ) -> Option<((Vec3, f32), f32)> {
        let mut min = Vec3::splat(f32::INFINITY);
        let mut max = -min;
        let mut included = vec![false; self.scene.len()];
        for (i, m) in world.iter().enumerate() {
            included[i] = selected.is_none()
                || selected == Some(i)
                || self.scene.parent(i).is_some_and(|p| included[p]);
            if !included[i] {
                continue;
            }
            let source = &self.model.nodes[self.scene.object(i).source];
            for p in &self.model.primitives[source.primitives.clone()] {
                for &j in &p.indices {
                    let point = m.transform_point3(p.vertices[j as usize].position.into());
                    min = min.min(point);
                    max = max.max(point);
                }
            }
        }
        let radius = (max - min).length() * 0.5;
        (radius.is_finite() && radius > 0.).then_some((((min + max) * 0.5, radius), min.y))
    }

    /// Closest visible triangle. Input uses top-left viewport coordinates
    /// normalized to [0,1] independently of resolution scaling and DPI.
    pub fn pick(&mut self, uv: Vec2) -> Option<usize> {
        self.pick_local(uv).map(|(i, _)| i)
    }
    pub(super) fn pick_local(&mut self, uv: Vec2) -> Option<(usize, Vec3)> {
        if self.size.contains(&0)
            || !uv.is_finite()
            || uv.min_element() < 0.
            || uv.max_element() > 1.
        {
            return None;
        }
        self.scene.update();
        let view = self.camera.view(Vec3::Y);
        let eye = view.camera.inverse();
        let origin = eye.transform_point3(Vec3::ZERO);
        let t = (view.vertical_fov * 0.5).tan();
        let aspect = self.size[0] as f32 / self.size[1] as f32;
        let direction = eye.transform_vector3(Vec3::new(
            (2. * uv.x - 1.) * aspect * t,
            (1. - 2. * uv.y) * t,
            -1.,
        ));
        let visible = self.scene.visibility();
        let mut nearest = view.far;
        let mut picked = None;
        for (i, m) in self.scene.matrices().iter().enumerate() {
            if !visible[i] {
                continue;
            }
            let source = &self.model.nodes[self.scene.object(i).source];
            let inv = m.inverse();
            let o = inv.transform_point3(origin);
            let d = inv.transform_vector3(direction);
            for primitive in &self.model.primitives[source.primitives.clone()] {
                let both = self.model.materials[primitive.selected(self.variant)].double_sided;
                for tri in primitive.indices.as_chunks::<3>().0 {
                    let [a, b, c] =
                        tri.map(|j| Vec3::from(primitive.vertices[j as usize].position));
                    let (e, f) = (b - a, c - a);
                    let h = d.cross(f);
                    let det = e.dot(h);
                    if det == 0. || (!both && det < 0.) {
                        continue;
                    }
                    let v = o - a;
                    let u = v.dot(h) / det;
                    if !(0.0..=1.).contains(&u) {
                        continue;
                    }
                    let q = v.cross(e);
                    let v = d.dot(q) / det;
                    let depth = f.dot(q) / det;
                    if v >= 0. && u + v <= 1. && depth >= view.near && depth < nearest {
                        nearest = depth;
                        picked = Some((i, o + d * depth));
                    }
                }
            }
        }
        picked
    }
}
