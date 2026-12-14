//! Course changes run on the owner thread before the next physics tick.
//! Offsets are relative to authored poses, so retries cannot accumulate drift.
use super::*;
use crate::save::{Checkpoint, Profile};
use tileink_runtime::bevy_tileink::{WindowScene, settings::Settings};

#[derive(Component, Reflect, Default)]
#[reflect(Component)]
pub struct NightShift {
    pub offset: [f32; 3],
}
#[derive(Component)]
struct Anchor(Vec3);
#[derive(Resource)]
struct Daylight(Settings);

#[derive(Clone, Copy)]
pub(super) enum Intent {
    Resume,
    New(bool),
}

type Relocatable = Or<(With<NightShift>, With<Guard>)>;

pub(super) fn remember(
    mut commands: Commands,
    scene: Res<WindowScene>,
    poses: Query<(Entity, &Transform), Relocatable>,
    night: Query<(), With<NightShift>>,
    mut run: ResMut<Run>,
) {
    commands.insert_resource(Daylight(scene.settings));
    run.has_night = !night.is_empty();
    for (id, pose) in &poses {
        commands.entity(id).insert(Anchor(pose.translation));
    }
}
pub(super) fn transition(w: &mut World) {
    let Some(intent) = w.resource_mut::<Controls>().transition.take() else {
        return;
    };
    let progress = w.resource::<Profile>();
    let saved = match intent {
        Intent::Resume => progress.resume.clone().unwrap_or_default(),
        Intent::New(night) => Checkpoint {
            night,
            ..Default::default()
        },
    };
    let mut r = w.remove_resource::<Run>().unwrap();
    let night = saved.night && r.has_night;
    let mut settings = w.resource::<Daylight>().0;
    if night {
        settings.environment *= 0.55;
        settings.intensity *= 0.58;
        settings.direction = 1.25;
    }
    w.resource_mut::<WindowScene>().settings = settings;
    for (origin, shift, mut t) in w
        .query::<(&Anchor, Option<&NightShift>, &mut Transform)>()
        .iter_mut(w)
    {
        t.translation = origin.0;
        if let Some(shift) = shift.filter(|_| night) {
            t.translation += Vec3::from(shift.offset);
        }
    }
    for mut flight in w.query::<&mut combat::Flight>().iter_mut(w) {
        *flight = Default::default();
    }
    let landing = w
        .query_filtered::<(&SceneObject, &Transform), With<Island>>()
        .iter(w)
        .find(|(obj, _)| obj.visible && obj.id == saved.island)
        .map(|(_, t)| t.translation);
    let mut count = 0;
    let mut cleared = 0;
    for (mut node, gem, guard) in w
        .query::<(&mut SceneObject, Has<Prism>, Has<Guard>)>()
        .iter_mut(w)
    {
        if gem || guard {
            node.visible = !saved.taken.contains(&node.id);
            if !node.visible {
                count += usize::from(gem);
                cleared += usize::from(guard);
            }
        }
    }
    let position = landing.unwrap_or(r.start);
    r = Run {
        start: r.start,
        checkpoint: position,
        checkpoint_id: landing.map_or(0, |_| saved.island),
        total: r.total,
        guards: r.guards,
        has_night: r.has_night,
        night,
        count,
        cleared,
        elapsed: saved.millis as f32 * 0.001,
        falls: saved.falls,
        health: saved.health,
        grounded: true,
        screen: Screen::Playing,
        immunity: if saved.millis > 0 { 1.2 } else { 0. },
        ..Default::default()
    };
    for mut t in w
        .query_filtered::<&mut Transform, With<Pilot>>()
        .iter_mut(w)
    {
        t.translation = position;
        t.rotation = Quat::IDENTITY;
    }
    for mut view in w.query::<&mut Orbit>().iter_mut(w) {
        *view = camera(position);
    }
    particles::reset(w);
    *w.resource_mut::<Controls>() = Controls::default();
    w.insert_resource(r);
}

#[test]
fn hidden_checkpoint_returns_to_start() {
    let mut w = World::new();
    w.insert_resource(Controls {
        transition: Some(Intent::Resume),
        ..Default::default()
    });
    w.insert_resource(Run {
        start: Vec3::Y,
        ..Default::default()
    });
    w.init_resource::<Profile>();
    w.resource_mut::<Profile>().resume = Some(Checkpoint {
        island: 7,
        ..Default::default()
    });
    w.insert_resource(WindowScene::default());
    w.insert_resource(Daylight(Settings::default()));
    w.spawn((
        Island {},
        SceneObject {
            id: 7,
            visible: false,
            source: 0,
        },
        Transform::from_xyz(15., 2., 0.),
    ));
    transition(&mut w);
    let r = w.resource::<Run>();
    assert_eq!((r.checkpoint_id, r.checkpoint), (0, Vec3::Y));
}
