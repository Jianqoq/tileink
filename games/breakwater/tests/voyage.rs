use bevy_ecs::prelude::Entity;
use bevy_input::{
    ButtonState,
    keyboard::{Key, KeyCode, KeyboardInput},
};
use breakwater::{Game, Helm};
use std::time::Duration;
use tileink_runtime::{
    bevy_tileink::RenderFrame, input::Input, playback::Playback, project::Project,
};

fn tick(play: &mut Playback) {
    play.advance(Duration::from_nanos(16_666_667));
}
fn key(play: &mut Playback, code: KeyCode) {
    play.input(Input::Key(KeyboardInput {
        key_code: code,
        logical_key: Key::Character(format!("{code:?}").into()),
        state: ButtonState::Pressed,
        text: None,
        repeat: false,
        window: Entity::PLACEHOLDER,
    }));
}
#[test]
fn voyage_stops_at_the_pier_and_pausing_freezes_the_field() -> anyhow::Result<()> {
    let studio = Project::open(env!("CARGO_MANIFEST_DIR"))?
        .load::<Game>()?
        .activate();
    let mut play = Playback::default();
    assert!(play.play(&studio));
    tick(&mut play);
    let state = |p: &Playback| p.world().unwrap().resource::<Helm>().position;
    let poses = |p: &Playback| {
        p.world()
            .unwrap()
            .resource::<RenderFrame>()
            .instances
            .iter()
            .map(|i| i.world)
            .collect::<Vec<_>>()
    };
    let start = state(&play);
    let before = poses(&play);
    assert!(before.len() >= 59);
    key(&mut play, KeyCode::KeyW);
    for _ in 0..180 {
        tick(&mut play);
    }
    let end = state(&play);
    assert!(start.y - end.y > 18.);
    assert!((end.y - 39.6).abs() < 0.01);
    let moved = poses(&play);
    // The hull, keeper, arms and ferry fleet all have independent world poses.
    assert!(moved.iter().zip(&before).filter(|(a, b)| a != b).count() >= 10);
    key(&mut play, KeyCode::KeyD);
    for _ in 0..48 {
        tick(&mut play);
    }
    assert!(state(&play).x > 3.);
    assert!(play.pause());
    let frozen = poses(&play);
    for _ in 0..12 {
        tick(&mut play);
    }
    assert_eq!(poses(&play), frozen);
    Ok(())
}
