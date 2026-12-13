use bevy_asset::Assets;
use bevy_ecs::prelude::*;
use bevy_reflect::TypePath;
use bevy_tileink::{SceneObject, WindowScene};
use glam::Vec3;
use std::time::{Duration, Instant};
use tileink_runtime::{
    editor::{
        Components, Kind,
        partition::{CellMember, CellState, StreamOrigin, WorldCell},
    },
    studio::Studio,
};

fn wait(app: &mut bevy_app::App, n: usize) {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        app.update();
        let w = app.world_mut();
        let states: Vec<_> = w.query::<&CellState>().iter(w).collect();
        assert!(
            Instant::now() < deadline,
            "waiting for {n} cells, got {states:?}"
        );
        if states.len() == n && states.iter().all(|s| **s == CellState::Resident) {
            break;
        }
        std::thread::sleep(Duration::from_millis(4));
    }
}
#[test]
fn cells_stream_with_hysteresis_and_rebase_the_surviving_world() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut cell = Studio::blank(Components::editor());
    cell.create(Kind::Cube, None)?;
    cell.save_scene(dir.path().join("yard.tkscene"))?;
    let mut s = Studio::blank(Components::editor());
    for x in [0., 30.] {
        s.create(Kind::Empty, None)?;
        let i = s.selected;
        let mut pose = s.scene.pose(i);
        pose.translation.x = x;
        s.scene.set_pose(i, pose);
        let key = WorldCell::type_path();
        s.add_component(key)?;
        s.write_component(key,Some(serde_json::json!({"scene":"yard.tkscene","half_size":[12.,10.,10.],"preload":4.,"margin":3.})))?;
    }
    s.save_scene(dir.path().join("main.tkscene"))?;
    let mut app = s.game_app();
    let start = app.world().resource::<WindowScene>().model.clone();
    let at = |a: &mut bevy_app::App, x| a.world_mut().insert_resource(StreamOrigin(Vec3::X * x));
    at(&mut app, 0.);
    wait(&mut app, 1);
    // Detaching a presentation must not discard the current residency
    // ledger or strand the restored handle at the old cell set.
    let scene = app.world_mut().remove_resource::<WindowScene>().unwrap();
    app.update();
    app.world_mut().insert_resource(scene);
    app.update();
    assert_eq!(
        app.world_mut()
            .query::<&CellMember>()
            .iter(app.world())
            .count(),
        2
    );
    at(&mut app, 15.);
    wait(&mut app, 2);
    let count = |w: &World| {
        let handle = &w.resource::<WindowScene>().model;
        w.resource::<Assets<tileink_runtime::asset::SharedModel>>()
            .get(handle)
            .unwrap()
            .materials
            .len()
    };
    assert_eq!(count(app.world()), 2);
    at(&mut app, 18.);
    app.update();
    assert_eq!(count(app.world()), 2);
    at(&mut app, 30.);
    wait(&mut app, 1);
    assert_eq!(count(app.world()), 1);
    let w = app.world_mut();
    let mut query = w.query_filtered::<&SceneObject, With<CellMember>>();
    assert_eq!(query.iter(w).count(), 2);
    let model = w
        .resource::<Assets<tileink_runtime::asset::SharedModel>>()
        .get(&w.resource::<WindowScene>().model)
        .unwrap();
    let mut slots: Vec<_> = query.iter(w).map(|o| o.source).collect();
    slots.sort_unstable();
    assert_eq!(slots, [s.model.nodes.len() + 1, s.model.nodes.len() + 2]);
    assert!(model.nodes[slots[0]].primitives.is_empty());
    assert_eq!(model.nodes[slots[1]].primitives.len(), 1);
    at(&mut app, 80.);
    wait(&mut app, 0);
    assert_eq!(app.world().resource::<WindowScene>().model, start);
    assert_eq!(query.iter(app.world()).count(), 0);
    Ok(())
}

#[test]
fn failed_or_recursive_cells_leave_the_base_unchanged() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut s = Studio::blank(Components::editor());
    let key = WorldCell::type_path();
    s.add_component(key)?;
    let mut v = s.scene.components(0)[key].clone();
    v["scene"] = "self.tkscene".into();
    s.write_component(key, Some(v.clone()))?;
    v["preload"] = (-2).into();
    assert!(s.write_component(key, Some(v)).is_err());
    s.save_scene(dir.path().join("self.tkscene"))?;
    let mut app = s.game_app();
    let original = app.world().resource::<WindowScene>().model.clone();
    app.world_mut().insert_resource(StreamOrigin(Vec3::ZERO));
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        app.update();
        let w = app.world_mut();
        if let Ok(CellState::Failed(reason)) = w.query::<&CellState>().single(w) {
            assert!(reason.contains("anchors"));
            break;
        }
        assert!(Instant::now() < end);
        std::thread::sleep(Duration::from_millis(4));
    }
    assert_eq!(app.world().resource::<WindowScene>().model, original);
    Ok(())
}

#[test]
fn additive_cell_links_still_resolve_after_saving_in_another_directory() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let folder = dir.path().join("harbor");
    std::fs::create_dir(&folder)?;
    let mut child = Studio::blank(Components::editor());
    child.create(Kind::Cube, None)?;
    child.save_scene(folder.join("yard.tkscene"))?;
    let mut layer = Studio::blank(Components::editor());
    let key = WorldCell::type_path();
    layer.add_component(key)?;
    layer.write_component(key,Some(serde_json::json!({"scene":"yard.tkscene","half_size":[12.,10.,10.],"preload":4.,"margin":3.})))?;
    let file = folder.join("layer.tkscene");
    layer.save_scene(&file)?;
    let mut parent = Studio::blank(Components::editor());
    parent.add_layer(tileink_runtime::editor::PreparedLayer::read(
        file,
        Components::editor(),
    )?)?;
    let main = dir.path().join("main.tkscene");
    parent.save_scene(&main)?;
    let json = std::fs::read_to_string(&main)?;
    let doc: serde_json::Value = serde_json::from_str(&json)?;
    let rel = doc["scene"]["nodes"][2]["components"][key]["scene"]
        .as_str()
        .unwrap();
    assert_eq!(
        std::path::Path::new(rel),
        std::path::Path::new("harbor").join("yard.tkscene")
    );
    let mut app = tileink_runtime::editor::Loaded::open(main)?
        .activate()
        .game_app();
    app.world_mut().insert_resource(StreamOrigin(Vec3::ZERO));
    wait(&mut app, 1);
    Ok(())
}

#[test]
fn removing_the_render_resource_suspends_streaming() {
    let mut app = Studio::default().game_app();
    app.world_mut().remove_resource::<WindowScene>();
    app.update();
}
