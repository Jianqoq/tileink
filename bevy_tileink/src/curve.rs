//! Author strands independently from triangle materials. This lets the
//! renderer filter narrow cables without inflating unrelated thin meshes.
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use bevy_transform::components::Transform;
use glam::{Mat4, Vec3};
use tileink::scene3d::curves::Strand;

#[derive(Clone, Copy, Debug, Component, Reflect)]
#[reflect(Component)]
#[require(Transform)]
pub struct CurveSegment {
    pub start: [f32; 3],
    pub end: [f32; 3],
    pub diameter: f32,
    pub color: [f32; 4],
}
impl Default for CurveSegment {
    fn default() -> Self {
        Self {
            start: [0.; 3],
            end: [0., 1., 0.],
            diameter: 0.01,
            color: [1.; 4],
        }
    }
}
impl CurveSegment {
    pub fn extract(&self, world: Mat4) -> Strand {
        // A circular cross-section under non-uniform scale becomes an ellipse.
        // Use the area-equivalent diameter perpendicular to the local axis.
        let axis = (Vec3::from(self.end) - Vec3::from(self.start))
            .try_normalize()
            .unwrap_or(Vec3::Y);
        let u = axis.any_orthonormal_vector();
        let v = axis.cross(u);
        let area = world
            .transform_vector3(u)
            .cross(world.transform_vector3(v))
            .length();
        Strand {
            start: world.transform_point3(self.start.into()),
            end: world.transform_point3(self.end.into()),
            diameter: self.diameter * area.sqrt(),
            color: self.color,
        }
    }
}
#[test]
fn curve_extraction_transforms_diameter_and_honors_parent_visibility() {
    use crate::{RenderFrame, SceneObject, TileinkPlugin};
    let mut app = bevy_app::App::new();
    app.add_plugins(TileinkPlugin);
    let root = app
        .world_mut()
        .spawn((
            SceneObject {
                id: 2,
                visible: true,
                source: 0,
            },
            Transform::from_xyz(2., 3., 4.),
        ))
        .id();
    app.world_mut().spawn((
        CurveSegment::default(),
        Transform::from_scale(Vec3::new(4., 3., 1.)),
        ChildOf(root),
    ));
    app.update();
    let s = app.world().resource::<RenderFrame>().curves[0];
    assert_eq!(s.start, Vec3::new(2., 3., 4.));
    assert_eq!(s.end, Vec3::new(2., 6., 4.));
    assert_eq!(s.diameter, 0.02);
    app.world_mut()
        .get_mut::<SceneObject>(root)
        .unwrap()
        .visible = false;
    app.update();
    assert!(app.world().resource::<RenderFrame>().curves.is_empty());
}
