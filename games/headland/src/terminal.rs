//! Swing visible pendants around fixed anchors.
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use bevy_time::{Time, Virtual};
use bevy_transform::components::Transform;
use glam::{Quat, Vec3};

#[derive(Component, Reflect, Default)]
#[reflect(Component)]
pub struct Pendant {
    pub anchor: Vec3,
    pub phase: f32,
}

impl Pendant {
    const CABLE: f32 = 0.88;
    pub fn at(position: Vec3) -> Self {
        Self {
            anchor: position + Vec3::Y * Self::CABLE,
            phase: position.z * 0.52 + position.x * 0.31,
        }
    }
    fn swing(&self, seconds: f32, pose: &mut Transform) {
        let angle = (seconds * 1.65 + self.phase).sin() * 0.105;
        pose.rotation = Quat::from_rotation_z(angle);
        pose.translation = self.anchor - pose.rotation * Vec3::Y * Self::CABLE;
    }
}

pub(super) fn swing(clock: Res<Time<Virtual>>, mut lamps: Query<(&Pendant, &mut Transform)>) {
    for (lamp, mut pose) in &mut lamps {
        lamp.swing(clock.elapsed_secs(), &mut pose);
    }
}

#[test]
fn pendant_moves_without_moving_the_anchor() {
    let lamp = Pendant::at(Vec3::new(1.94, 5.96, 1.));
    let mut pose = Transform::default();
    let mut x = f32::INFINITY;
    for t in [0., 1., 3., 6.] {
        lamp.swing(t, &mut pose);
        assert!(
            (pose.translation + pose.rotation * Vec3::Y * Pendant::CABLE)
                .abs_diff_eq(lamp.anchor, 1e-5)
        );
        assert!((pose.translation.x - 1.94).abs() <= 0.1);
        assert_ne!(pose.translation.x, x);
        x = pose.translation.x;
    }
}

#[test]
fn terminal_scene_keeps_visible_pendants_and_open_aisle() -> anyhow::Result<()> {
    use crate::{Footprint, Game};
    use bevy_reflect::TypePath;
    use tileink_runtime::project::Project;
    let mut project = Project::open(env!("CARGO_MANIFEST_DIR"))?;
    project.scene = project.root.join("scenes/station.tkscene");
    let studio = project.load::<Game>()?.activate();
    let scene = &studio.scene;
    let mut lamps = 0;
    for i in 0..scene.len() {
        if !scene.object(i).visible {
            continue;
        }
        if scene.world().get::<Pendant>(scene.entity(i)).is_some() {
            assert_eq!(scene.name(i), "Swing lamp");
            lamps += 1;
        }
        if let Some(bounds) = scene.world().get::<Footprint>(scene.entity(i)) {
            let t = scene.pose(i).translation;
            if (-14.0..2.0).contains(&t.z) {
                assert!(t.x.abs() - bounds.width > 1., "{}", Footprint::type_path());
            }
        }
    }
    assert_eq!(lamps, 12);
    Ok(())
}
