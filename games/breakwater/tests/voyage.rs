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

#[test]
fn graphics_draft_is_local_to_play_until_applied() -> anyhow::Result<()> {
    use tileink_runtime::{bevy_tileink::WindowScene, quality::MenuState};
    let studio = Project::open(env!("CARGO_MANIFEST_DIR"))?
        .load::<Game>()?
        .activate();
    let mut play = Playback::default();
    assert!(play.play(&studio));
    tick(&mut play);
    let settings = |p: &Playback| p.world().unwrap().resource::<WindowScene>().settings;
    let initial = settings(&play);
    key(&mut play, KeyCode::KeyG);
    tick(&mut play);
    assert!(play.world().unwrap().resource::<MenuState>().is_open());
    key(&mut play, KeyCode::ArrowRight);
    tick(&mut play);
    assert_eq!(settings(&play), initial);
    key(&mut play, KeyCode::Escape);
    tick(&mut play);
    assert!(!play.world().unwrap().resource::<MenuState>().is_open());
    assert_eq!(settings(&play), initial);
    Ok(())
}

// A genuine crossing changes both the active cells and the resident tier.
// The ship's home island remains in the base scene throughout the swap.
#[test]
fn crossing_the_archipelago_streams_the_same_island_at_two_scales() -> anyhow::Result<()> {
    use bevy_ecs::prelude::{Name, World};
    use bevy_transform::components::Transform;
    use tileink_runtime::editor::partition::{CellMember, CellState, StreamOrigin, WorldCell};
    let studio = Project::open(env!("CARGO_MANIFEST_DIR"))?
        .load::<Game>()?
        .activate();
    let mut app = studio.game_app();
    let w = app.world_mut();
    let anchors = w
        .query::<(Entity, &WorldCell, &Transform)>()
        .iter(w)
        .map(|(id, _, p)| (id, p.translation))
        .collect::<Vec<_>>();
    assert_eq!(anchors.len(), 48);
    // All islands are within sight across the water at the home port.
    // Count unique owners so a duplicate cannot mask a gap on the horizon.
    app.world_mut()
        .insert_resource(StreamOrigin(glam::Vec3::ZERO));
    let until = std::time::Instant::now() + Duration::from_secs(15);
    loop {
        app.update();
        let w = app.world_mut();
        let visible = w
            .query::<(&CellMember, &Name)>()
            .iter(w)
            .filter(|(_, name)| name.starts_with("Skyline"))
            .map(|(member, _)| member.0)
            .collect::<std::collections::HashSet<_>>();
        if anchors.iter().all(|(id, _)| visible.contains(id)) {
            break;
        }
        assert!(
            std::time::Instant::now() < until,
            "only {} islands visible",
            visible.len()
        );
        std::thread::sleep(Duration::from_millis(3));
    }
    let (id, at) = anchors[0];
    let layer = |w: &mut World| {
        w.query::<(&CellMember, &Name)>()
            .iter(w)
            .find(|(m, _)| m.0 == id)
            .map(|(_, n)| n.to_string())
    };
    for (distance, name) in [(0., "Village"), (330., "Skyline"), (0., "Village")] {
        app.world_mut()
            .insert_resource(StreamOrigin(at + glam::Vec3::Z * distance));
        let until = std::time::Instant::now() + Duration::from_secs(15);
        loop {
            app.update();
            let w = app.world_mut();
            if let Some(CellState::Failed(e)) = w.get::<CellState>(id) {
                anyhow::bail!("layer failed: {e}");
            }
            let n = layer(w);
            if n.as_deref().is_some_and(|s| s.starts_with(name)) {
                break;
            }
            assert!(
                std::time::Instant::now() < until,
                "expected {name}, got {n:?}"
            );
            std::thread::sleep(Duration::from_millis(3));
        }
    }
    Ok(())
}

// Renderable tiers and HUD are consequences of real Bevy input, not
// test-only commands. Exercise the full expedition in both directions.
fn release(play: &mut Playback, code: KeyCode) {
    play.input(Input::Key(KeyboardInput {
        key_code: code,
        logical_key: Key::Character(format!("{code:?}").into()),
        state: ButtonState::Released,
        text: None,
        repeat: false,
        window: Entity::PLACEHOLDER,
    }));
}
fn tap(play: &mut Playback, code: KeyCode) {
    key(play, code);
    tick(play);
    release(play, code);
    tick(play);
}
fn travel(play: &mut Playback, code: KeyCode, frames: usize) {
    key(play, code);
    for _ in 0..frames {
        tick(play);
    }
    release(play, code);
    tick(play);
}
#[test]
fn keepers_can_light_one_beacon_per_island_and_reboard() -> anyhow::Result<()> {
    use breakwater::Expedition;
    use tileink_runtime::bevy_tileink::WindowScene;
    let studio = Project::open(env!("CARGO_MANIFEST_DIR"))?
        .load::<Game>()?
        .activate();
    let mut play = Playback::default();
    assert!(play.play(&studio));
    let status = |p: &Playback| {
        let state = p.world().unwrap().resource::<Expedition>();
        (state.ashore(), state.lights())
    };
    let settings = |p: &Playback| p.world().unwrap().resource::<WindowScene>().settings;
    tap(&mut play, KeyCode::KeyE);
    assert_eq!(status(&play), (false, 0));
    travel(&mut play, KeyCode::KeyW, 115);
    tap(&mut play, KeyCode::KeyE);
    assert_eq!(status(&play), (true, 0));
    assert_eq!(settings(&play).ocean.wakes[0].velocity, [0.; 2]);
    let day = settings(&play).weather;
    tap(&mut play, KeyCode::KeyT);
    assert_eq!(
        settings(&play).weather.hour,
        (day.hour + 12.).rem_euclid(24.)
    );
    tap(&mut play, KeyCode::KeyB);
    travel(&mut play, KeyCode::KeyW, 530);
    let front = settings(&play).weather;
    assert!(front.fog > day.fog && front.coverage > day.coverage);
    for _ in 0..2 {
        tap(&mut play, KeyCode::KeyE);
        assert_eq!(status(&play), (true, 1));
    }
    travel(&mut play, KeyCode::KeyS, 510);
    tap(&mut play, KeyCode::KeyE);
    assert_eq!(status(&play), (false, 1));
    travel(&mut play, KeyCode::KeyS, 65);
    assert!(play.world().unwrap().resource::<Helm>().position.y > 47.);
    assert!(play.stop());
    assert!(play.play(&studio));
    assert_eq!(status(&play), (false, 0));
    Ok(())
}

#[test]
fn slats_retain_full_geometry_and_filtered_linear_coverage() -> anyhow::Result<()> {
    let assets = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets");
    for name in ["Archipelago", "Village0", "Village3"] {
        let model = tileink_runtime::asset::Model::load(assets.join(format!("{name}.glb")))?;
        let deck = model
            .primitives
            .iter()
            .find(|p| !p.lods.is_empty())
            .expect("missing deck LOD");
        assert_eq!(deck.indices.len(), 120 * 3);
        let [lod] = deck.lods.as_slice() else {
            panic!("expected one filtered level")
        };
        assert_eq!(lod.axis, tileink::scene3d::LodErrorAxis::Z);
        assert!((lod.error - 0.02).abs() < 1e-6);
        assert_eq!(lod.indices.len(), 66 * 3);
        assert!(lod.attributes.iter().all(|a| a.color[3] == 1.));
        assert!(lod.attributes.iter().any(|a| a.color[0] < 0.9));
    }
    Ok(())
}

#[test]
fn mooring_releases_hull_pressure_and_wading_adds_foot_contacts() -> anyhow::Result<()> {
    use tileink_runtime::bevy_tileink::WindowScene;
    let studio = Project::open(env!("CARGO_MANIFEST_DIR"))?
        .load::<Game>()?
        .activate();
    let mut play = Playback::default();
    assert!(play.play(&studio));
    let count = |p: &Playback| {
        p.world()
            .unwrap()
            .resource::<WindowScene>()
            .settings
            .ocean
            .coast
            .contacts
            .iter()
            .filter(|b| b.radius > 0.)
            .count()
    };
    travel(&mut play, KeyCode::KeyW, 115);
    assert_eq!(count(&play), 4);
    tap(&mut play, KeyCode::KeyE);
    assert_eq!(count(&play), 0);
    key(&mut play, KeyCode::Space);
    travel(&mut play, KeyCode::KeyS, 28);
    let coast = play
        .world()
        .unwrap()
        .resource::<WindowScene>()
        .settings
        .ocean
        .coast;
    for foot in &coast.contacts[..2] {
        let dist = coast
            .banks
            .iter()
            .filter(|b| b.radius > 0.)
            .map(|b| glam::Vec2::from(foot.center).distance(b.center.into()) - b.radius)
            .fold(f32::INFINITY, f32::min);
        assert!(dist > 0. && dist < 1.2, "outside the wet shelf: {dist}");
    }
    assert_eq!(count(&play), 2);
    release(&mut play, KeyCode::Space);
    travel(&mut play, KeyCode::KeyW, 40);
    tap(&mut play, KeyCode::Space);
    assert_eq!(count(&play), 0);
    Ok(())
}
