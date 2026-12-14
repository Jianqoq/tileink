//! Serializable Bevy-side inputs. The GPU receives an emitter and its clock,
//! never per-particle data. Callers without a time plugin can seek explicitly.
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use bevy_transform::components::Transform;
use tileink::scene3d::{Mat4, particles::Emitter};

#[derive(Clone, Copy, Debug, Component, Reflect)]
#[reflect(Component)]
#[require(Transform)]
pub struct ParticleEmitter {
    pub enabled: bool,
    pub count: u32,
    pub lifetime: f32,
    pub seconds: f32,
    pub velocity: [f32; 3],
    pub spread: f32,
    pub gravity: f32,
    pub color: [f32; 3],
    pub radius: [f32; 4],
    pub opacity: [f32; 4],
    pub seed: u32,
    pub trail: f32,
}
impl Default for ParticleEmitter {
    fn default() -> Self {
        let e = Emitter::default();
        Self {
            enabled: true,
            count: e.count,
            lifetime: e.lifetime,
            seconds: e.seconds,
            velocity: e.velocity.into(),
            spread: e.spread,
            gravity: e.gravity,
            color: e.color,
            radius: e.radius,
            opacity: e.opacity,
            seed: e.seed,
            trail: e.trail,
        }
    }
}
impl ParticleEmitter {
    pub fn extract(&self, world: Mat4) -> Emitter {
        Emitter {
            position: world.w_axis.truncate(),
            velocity: world.transform_vector3(self.velocity.into()),
            spread: self.spread,
            gravity: self.gravity,
            count: self.count,
            lifetime: self.lifetime,
            color: self.color,
            radius: self.radius,
            opacity: self.opacity,
            seed: self.seed,
            trail: self.trail,
            seconds: self.seconds,
        }
    }
}
#[test]
fn particles_follow_transform_visibility_and_shared_time() {
    use crate::{RenderFrame, SceneObject, TileinkPlugin};
    use glam::Vec3;
    let mut app = bevy_app::App::new();
    app.add_plugins(TileinkPlugin);
    let root = app
        .world_mut()
        .spawn((
            SceneObject {
                id: 1,
                visible: true,
                source: 0,
            },
            Transform::from_xyz(0., 2., 1.),
        ))
        .id();
    app.world_mut().spawn((
        ParticleEmitter::default(),
        Transform::from_xyz(1., 0., 0.),
        ChildOf(root),
    ));
    app.update();
    let p = app.world().resource::<RenderFrame>().particles[0];
    assert_eq!(p.position, Vec3::new(1., 2., 1.));
    app.update();
    assert_eq!(app.world().resource::<RenderFrame>().particles[0], p);
    app.world_mut()
        .get_mut::<SceneObject>(root)
        .unwrap()
        .visible = false;
    app.update();
    assert!(app.world().resource::<RenderFrame>().particles.is_empty());
}
