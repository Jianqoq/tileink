use bevy_ecs::prelude::Entity;
use bevy_input::{
    ButtonState,
    keyboard::{Key, KeyCode as K, KeyboardInput},
};
use std::time::Duration;
use tileink_runtime::{
    bevy_tileink::RenderFrame, input::Input, playback::Playback, project::Project,
};
use windglass::{Game, Journey, Stage};
fn key(play: &mut Playback, code: K, down: bool) {
    play.input(Input::Key(KeyboardInput {
        key_code: code,
        logical_key: Key::Character(format!("{code:?}").into()),
        state: if down {
            ButtonState::Pressed
        } else {
            ButtonState::Released
        },
        text: None,
        repeat: false,
        window: Entity::PLACEHOLDER,
    }));
}
fn frame(play: &mut Playback) {
    play.advance(Duration::from_nanos(16_666_667));
}

fn play() -> anyhow::Result<Playback> {
    let s = Project::open(env!("CARGO_MANIFEST_DIR"))?
        .load::<Game>()?
        .activate();
    let mut p = Playback::default();
    assert!(p.play(&s));
    frame(&mut p);
    Ok(p)
}
fn journey(p: &Playback) -> &Journey {
    p.world().unwrap().resource()
}
fn tap(p: &mut Playback, k: K) {
    key(p, k, true);
    frame(p);
    key(p, k, false);
    frame(p);
}
fn walk(p: &mut Playback, code: K, target: f32) {
    let pos = |p: &Playback| {
        if matches!(code, K::KeyW | K::KeyS) {
            journey(p).position.z
        } else {
            journey(p).position.x
        }
    };
    let sign = (target - pos(p)).signum();
    key(p, code, true);
    for _ in 0..540 {
        frame(p);
        if (target - pos(p)) * sign <= 0. {
            break;
        }
    }
    key(p, code, false);
    frame(p);
    assert!(
        (pos(p) - target).abs() < 0.21,
        "{code:?} to {target}, stopped at {:?}",
        journey(p).position
    );
}
#[test]
fn the_whole_quest_works_in_non_sequential_order_with_real_input() -> anyhow::Result<()> {
    let mut p = play()?;
    assert_eq!(journey(&p).stage, Stage::Meet);
    assert_eq!(journey(&p).nearby, Some(0));
    tap(&mut p, K::KeyE);
    assert_eq!(journey(&p).stage, Stage::Explore);
    key(&mut p, K::ShiftLeft, true);
    walk(&mut p, K::KeyW, 3.);
    tap(&mut p, K::KeyE);
    assert_eq!(journey(&p).count(), 0);
    walk(&mut p, K::KeyD, 23.6);
    tap(&mut p, K::KeyE);
    tap(&mut p, K::KeyE);
    assert_eq!(journey(&p).lit, [false, false, true]);
    walk(&mut p, K::KeyA, -23.6);
    tap(&mut p, K::KeyE);
    assert_eq!(journey(&p).lit, [false, true, true]);
    walk(&mut p, K::KeyD, 0.);
    walk(&mut p, K::KeyW, -19.8);
    tap(&mut p, K::KeyE);
    assert_eq!(journey(&p).stage, Stage::Return);
    assert_eq!(
        p.world().unwrap().resource::<RenderFrame>().particles.len(),
        3
    );
    walk(&mut p, K::KeyS, 19.);
    tap(&mut p, K::KeyE);
    assert_eq!(journey(&p).stage, Stage::Complete);
    tap(&mut p, K::KeyR);
    assert_eq!(journey(&p).stage, Stage::Meet);
    assert_eq!(journey(&p).count(), 0);
    assert!(
        p.world()
            .unwrap()
            .resource::<RenderFrame>()
            .particles
            .is_empty()
    );
    Ok(())
}
#[test]
fn jumping_pause_navigation_and_locked_bells() -> anyhow::Result<()> {
    use tileink_runtime::navigation::TraceLog;
    let mut p = play()?;
    tap(&mut p, K::Space);
    let height = journey(&p).position.y;
    assert!(height > 0.);
    assert!(p.pause());
    frame(&mut p);
    assert_eq!(journey(&p).position.y, height);
    assert!(p.resume());
    walk(&mut p, K::KeyW, -19.6);
    assert_eq!(journey(&p).position.y, 0.);
    assert_eq!(journey(&p).nearby, Some(1));
    assert_eq!(p.world().unwrap().resource::<TraceLog>().0.len(), 1);
    tap(&mut p, K::KeyE);
    assert_eq!(journey(&p).stage, Stage::Meet);
    assert_eq!(journey(&p).count(), 0);
    Ok(())
}

#[test]
fn companion_keeps_the_camera_lane_clear() -> anyhow::Result<()> {
    use bevy_transform::components::Transform;
    use tileink_runtime::navigation::TraceLog;
    let mut p = play()?;
    walk(&mut p, K::KeyW, 14.);
    for _ in 0..60 {
        frame(&mut p);
    }
    let w = p.world().unwrap();
    let wisp = *w.resource::<TraceLog>().0.keys().next().unwrap();
    let offset = w.get::<Transform>(wisp).unwrap().translation - journey(&p).position;
    assert!(
        offset.x.abs() > 1.,
        "wisp is directly behind the camera subject {offset}"
    );
    tap(&mut p, K::KeyR);
    let w = p.world().unwrap();
    let delta = w.get::<Transform>(wisp).unwrap().translation - journey(&p).position;
    assert!(delta.length() < 3.);
    Ok(())
}
