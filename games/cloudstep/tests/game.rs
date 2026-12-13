use bevy_ecs::prelude::Entity;
use bevy_input::{
    ButtonState,
    keyboard::{Key, KeyCode as K, KeyboardInput},
};
use cloudstep::{Game, Run};
use std::time::Duration;
use tileink_runtime::{
    bevy_tileink::RenderFrame, input::Input, playback::Playback, project::Project,
};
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
fn position(p: &Playback) -> glam::Vec3 {
    p.world().unwrap().resource::<RenderFrame>().instances[0]
        .world
        .w_axis
        .truncate()
}
fn start() -> anyhow::Result<Playback> {
    let s = Project::open(env!("CARGO_MANIFEST_DIR"))?
        .load::<Game>()?
        .activate();
    let mut play = Playback::default();
    assert!(play.play(&s));
    assert_eq!(play.world().unwrap().resource::<Run>().total, 5);
    Ok(play)
}
#[test]
fn crossing_the_edge_respawns_and_restart_clears_progress() -> anyhow::Result<()> {
    let mut play = start()?;
    key(&mut play, K::KeyA, true);
    for _ in 0..95 {
        frame(&mut play);
    }
    assert_eq!(play.world().unwrap().resource::<Run>().falls, 1);
    key(&mut play, K::KeyR, true);
    frame(&mut play);
    assert_eq!(play.world().unwrap().resource::<Run>().falls, 0);
    assert!((position(&play).z - 1.4).abs() < 0.01);
    Ok(())
}
#[test]
fn complete_the_course_with_real_preview_input() -> anyhow::Result<()> {
    let mut p = start()?;
    let mut left = false;
    let mut right = false;
    key(&mut p, K::KeyW, true);
    for (i, (x, z)) in [
        (-0.85, -6.5),
        (0.55, -11.9),
        (1.8, -17.4),
        (-0.1, -23.),
        (-1.4, -28.5),
        (0., -35.),
    ]
    .into_iter()
    .enumerate()
    {
        let mut jumped = false;
        for _ in 0..120 {
            let pos = position(&p);
            if pos.z <= z + 0.05 {
                break;
            }
            let a = pos.x > x + 0.4;
            let d = pos.x < x - 0.4;
            if a != left {
                key(&mut p, K::KeyA, a);
                left = a;
            }
            if d != right {
                key(&mut p, K::KeyD, d);
                right = d;
            }
            let jump = !jumped && pos.z - z < 4.8;
            if jump {
                key(&mut p, K::Space, true);
                jumped = true
            }
            frame(&mut p);
            if jump {
                key(&mut p, K::Space, false)
            }
            if p.world().unwrap().resource::<Run>().won {
                break;
            }
        }
        let r = p.world().unwrap().resource::<Run>();
        assert_eq!(r.falls, 0, "leg {i}, {:?}", position(&p));
        assert_eq!(r.count, (i + 1).min(5), "leg {i}, {:?}", position(&p));
    }
    assert!(p.world().unwrap().resource::<Run>().won);
    key(&mut p, K::KeyR, true);
    frame(&mut p);
    let r = p.world().unwrap().resource::<Run>();
    assert!(!r.won && r.count == 0);
    Ok(())
}
