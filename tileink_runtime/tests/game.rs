use bevy_asset::Assets;
use bevy_ecs::prelude::*;
use bevy_reflect::TypePath;
use bevy_tileink::{RenderFrame, WindowScene};
use bevy_time::TimeUpdateStrategy;
use bevy_transform::components::Transform;
use std::time::Duration;
use tileink_runtime::{asset::SharedModel, editor::Loaded, game::Spin, studio::Studio};
#[test]
fn unsaved_changes_and_saved_document_enter_the_same_simulation() -> anyhow::Result<()> {
    let mut s = Studio::default();
    s.prepare_view([960, 640]);
    s.write_component(
        Spin::type_path(),
        Some(serde_json::json!({"degrees_per_second":90.})),
    )?;
    s.edit(None, |s| {
        s.model.materials[0].roughness = 0.38;
        s.scene.rename(0, "Revolved");
        s.settings.sky_brightness = 2.;
    });
    let mut a = s.game_app();
    assert!(s.dirty());
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("roundtrip.tkscene");
    s.save_scene(&path)?;
    let mut disk = Loaded::open(path)?.activate();
    disk.prepare_view([960, 640]);
    let mut b = disk.game_app();
    let mut frames = vec![];
    for app in [&mut a, &mut b] {
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::ZERO));
        app.update();
        let before = app.world().resource::<RenderFrame>().instances[0].world;
        app.insert_resource(TimeUpdateStrategy::FixedTimesteps(1));
        app.update();
        let state = app.world().resource::<WindowScene>();
        assert_eq!(state.settings.sky_brightness, 2.);
        let handle = state.model.clone();
        let model = app
            .world()
            .resource::<Assets<SharedModel>>()
            .get(&handle)
            .unwrap();
        assert_eq!(model.materials[0].roughness, 0.38);
        let frame = app.world().resource::<RenderFrame>();
        assert_ne!(frame.instances[0].world, before);
        frames.push(frame.instances[0].world);
        let mut q = app.world_mut().query::<(&Name, &Transform, &Spin)>();
        let (name, pose, spin) = q.single(app.world())?;
        assert_eq!(name.as_str(), "Revolved");
        assert_eq!(spin.degrees_per_second, 90.);
        assert!((pose.rotation.to_axis_angle().1 - 1.5f32.to_radians()).abs() < 1e-5);
        app.world_mut()
            .resource_mut::<Assets<SharedModel>>()
            .get_mut(&handle)
            .unwrap()
            .materials[0]
            .roughness = 0.7;
    }
    assert_eq!(frames[0], frames[1]);
    assert_eq!(s.model.materials[0].roughness, 0.38);
    assert_eq!(s.scene.pose(0), Transform::IDENTITY);
    Ok(())
}
#[test]
fn headless_game_finishes_plugins_before_the_first_manual_tick() {
    let mut app = Studio::default().game_app();
    assert_eq!(app.plugins_state(), bevy_app::PluginsState::Cleaned);
    app.insert_resource(TimeUpdateStrategy::FixedTimesteps(1));
    app.update();
    app.update();
    assert!(!app.world().resource::<RenderFrame>().instances.is_empty());
}
