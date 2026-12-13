//! Projection, hit testing and drag constraints share one camera and local
//! frame. The frame is frozen on press, even if the pivot subsequently moves.
use crate::studio::Studio;
use bevy_transform::components::Transform;
use glam::{Mat4, Quat, Vec2, Vec3};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tool {
    Orbit,
    Pan,
    #[default]
    Move,
    Rotate,
    Scale,
}
impl Tool {
    pub fn edits(self) -> bool {
        matches!(self, Self::Move | Self::Rotate | Self::Scale)
    }
}
const AXES: [Vec3; 3] = [Vec3::X, Vec3::Y, Vec3::Z];
#[derive(Clone, Copy)]
pub struct Projection {
    pub size: Vec2,
    pub view: Mat4,
    focal: f32,
    near: f32,
}
impl Projection {
    pub fn new(s: &Studio, size: Vec2) -> Self {
        let view = s.camera.view(Vec3::Y);
        Self {
            size,
            view: view.camera,
            focal: size.y * 0.5 / (view.vertical_fov * 0.5).tan(),
            near: view.near,
        }
    }
    pub fn project(&self, world: Vec3) -> Option<Vec2> {
        let p = self.view.transform_point3(world);
        if !p.is_finite() || -p.z < self.near {
            return None;
        }
        Some(self.size * 0.5 + Vec2::new(p.x, -p.y) * (self.focal / -p.z))
    }
    fn ray(&self, p: Vec2) -> (Vec3, Vec3) {
        let inverse = self.view.inverse();
        let v = (p - self.size * 0.5) / self.focal;
        (
            inverse.w_axis.truncate(),
            inverse.transform_vector3(Vec3::new(v.x, -v.y, -1.)),
        )
    }
}
pub struct Gizmo {
    pub center: Vec2,
    pub curves: [Vec<Vec2>; 3],
    pub tool: Tool,
    local: Projection,
    radii: Vec3,
    pose: Transform,
    id: (bevy_ecs::world::WorldId, bevy_ecs::entity::Entity),
}
#[derive(Clone, Copy)]
pub struct Gesture {
    pub axis: usize,
    tool: Tool,
    local: Projection,
    id: (bevy_ecs::world::WorldId, bevy_ecs::entity::Entity),
    pose: Transform,
    start: Vec2,
    reference: Vec3,
    radius: f32,
}
fn constraint(p: Projection, tool: Tool, index: usize, pointer: Vec2) -> Option<Vec3> {
    let (o, d) = p.ray(pointer);
    let axis = AXES[index];
    if tool == Tool::Rotate {
        // The local ring lies in the plane normal to the rotation axis.
        if d[index].abs() < 1e-6 * d.length() {
            return None;
        }
        let t = -o[index] / d[index];
        if t <= 0. {
            return None;
        }
        return (o + d * t).try_normalize();
    }
    // Closest point on the selected local line to the pointer ray.
    let perpendicular = d - axis * d[index];
    let denom = perpendicular.length_squared();
    if denom < 1e-6 * d.length_squared() {
        return None;
    }
    let t = -o.dot(perpendicular) / denom;
    (t > 0.).then_some(axis * (o[index] + t * d[index]))
}
impl Gizmo {
    pub fn new(s: &Studio, tool: Tool, size: Vec2) -> Option<Self> {
        if !tool.edits() || size.min_element() <= 0. || !size.is_finite() {
            return None;
        }
        let i = s.selected;
        let mut cursor = Some(i);
        while let Some(index) = cursor {
            if !s.scene.object(index).visible {
                return None;
            }
            cursor = s.scene.parent(index);
        }
        let mut local = Projection::new(s, size);
        let pose = s.scene.pose(i);
        let parent = s
            .scene
            .parent(i)
            .map_or(Mat4::IDENTITY, |p| s.scene.global(p));
        local.view *= parent * Mat4::from_rotation_translation(pose.rotation, pose.translation);
        let center = local.project(Vec3::ZERO)?;
        let radius = if tool == Tool::Rotate { 76. } else { 95. };
        let extent = radius * (-local.view.w_axis.z) / local.focal;
        let radii = Vec3::from(AXES.map(|a| extent / local.view.transform_vector3(a).length()));
        if !radii.is_finite() {
            return None;
        }
        let curves = std::array::from_fn(|j| {
            if tool == Tool::Rotate {
                let u = AXES[(j + 1) % 3];
                let v = AXES[(j + 2) % 3];
                (0..=80)
                    .map(|k| {
                        let (a, b) = (std::f32::consts::TAU * k as f32 / 80.).sin_cos();
                        // Use one local radius so each quarter of the visible ring
                        // represents exactly 90 degrees even under nonuniform parents.
                        local.project((u * b + v * a) * radii[(j + 1) % 3].min(radii[(j + 2) % 3]))
                    })
                    .collect::<Option<Vec<_>>>()
                    .unwrap_or_default()
            } else if let Some(end) = local.project(AXES[j] * radii[j])
                && end.distance(center) > 14.
            {
                vec![center, end]
            } else {
                Vec::new()
            }
        });
        Some(Self {
            center,
            curves,
            local,
            radii,
            pose,
            tool,
            id: (s.scene.world().id(), s.scene.entity(i)),
        })
    }
    pub fn begin(&self, pointer: Vec2) -> Option<Gesture> {
        if pointer.distance(self.center) < 8. {
            return None;
        }
        let mut hit = None;
        let mut best = 9.;
        for (axis, points) in self.curves.iter().enumerate() {
            for pair in points.windows(2) {
                let delta = pair[1] - pair[0];
                let t = ((pointer - pair[0]).dot(delta) / delta.length_squared()).clamp(0., 1.);
                let distance = (pair[0] + t * delta).distance(pointer);
                if distance < best
                    && let Some(reference) = constraint(self.local, self.tool, axis, pointer)
                {
                    best = distance;
                    hit = Some(Gesture {
                        axis,
                        tool: self.tool,
                        local: self.local,
                        pose: self.pose,
                        start: pointer,
                        reference,
                        radius: self.radii[axis],
                        id: self.id,
                    });
                }
            }
        }
        hit
    }
}
impl Gesture {
    pub fn preview(&self, s: &mut Studio, delta: Vec2) {
        if (s.scene.world().id(), s.scene.entity(s.selected)) != self.id {
            return;
        }
        let Some(now) = constraint(self.local, self.tool, self.axis, self.start + delta) else {
            return;
        };
        let mut next = self.pose;
        let axis = AXES[self.axis];
        let change = (now - self.reference)[self.axis];
        match self.tool {
            Tool::Move => next.translation += self.pose.rotation * (axis * change),
            Tool::Scale => next.scale[self.axis] *= (1. + change / self.radius).clamp(0.01, 100.),
            Tool::Rotate => {
                let angle = axis
                    .dot(self.reference.cross(now))
                    .atan2(self.reference.dot(now));
                next.rotation =
                    (self.pose.rotation * Quat::from_axis_angle(axis, angle)).normalize();
            }
            _ => return,
        }
        if next.to_matrix().inverse().is_finite() && next.to_matrix().is_finite() {
            s.scene.set_pose(s.selected, next);
        }
    }
    /// The transient drag does not disturb redo. On release, record exactly
    /// one before-image regardless of pointer frequency or time spent dragging.
    pub fn finish(self, s: &mut Studio, cancel: bool) {
        // Resolve the original entity even if a selection command ran
        // before pointer release. Never strand a preview outside history.
        if self.id.0 != s.scene.world().id() {
            return;
        }
        let Some(i) = s.scene.index_of(self.id.1) else {
            return;
        };
        let next = s.scene.pose(i);
        s.scene.set_pose(i, self.pose);
        if !cancel && next != self.pose {
            s.edit(None, |s| s.scene.set_pose(i, next));
        }
        s.scene.update();
    }
}
