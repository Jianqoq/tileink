use bevy_asset::Assets;
use bevy_ecs::prelude::*;
use bevy_reflect::TypePath;
use bevy_tileink::{RenderFrame, SceneObject, WindowScene};
use glam::Vec3;
use std::time::{Duration, Instant};
use tileink_runtime::{
    editor::{
        Components, Kind,
        partition::{CellMember, CellState, StreamBudget, StreamOrigin, WorldCell},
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
fn cells_stream_with_hysteresis_without_rebuilding_surviving_models() -> anyhow::Result<()> {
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
    let assets = |w: &World| {
        w.resource::<Assets<tileink_runtime::asset::SharedModel>>()
            .len()
    };
    let baseline = assets(app.world());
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
    let retained = app.world().resource::<WindowScene>().model.clone();
    at(&mut app, 15.);
    wait(&mut app, 2);
    let count = |w: &World| w.resource::<RenderFrame>().segments.len();
    assert_eq!(app.world().resource::<WindowScene>().model, start);
    let frame = app.world().resource::<RenderFrame>();
    let right = frame
        .instances
        .iter()
        .find(|o| o.segment.is_some() && o.world.w_axis.x > 25.)
        .unwrap();
    let survivor = frame.segments[right.segment.unwrap()].clone();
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
    let frame = w.resource::<RenderFrame>();
    assert!(std::ptr::eq(&*frame.segments[0], &*survivor));
    let mut slots: Vec<_> = query.iter(w).map(|o| o.source).collect();
    slots.sort_unstable();
    assert_eq!(slots, [0, 1]);
    assert!(survivor.nodes[slots[0]].primitives.is_empty());
    assert_eq!(survivor.nodes[slots[1]].primitives.len(), 1);
    assert!(
        frame
            .instances
            .iter()
            .filter(|i| i.segment.is_some())
            .all(|i| i.segment == Some(0))
    );
    let usage = app.world().resource::<StreamBudget>().used_bytes();
    assert!(usage > 0);
    app.world_mut().resource_mut::<StreamBudget>().limit_bytes = usage - 1;
    app.update();
    assert_eq!(count(app.world()), 0);
    assert_eq!(app.world().resource::<StreamBudget>().used_bytes(), 0);
    app.world_mut().resource_mut::<StreamBudget>().limit_bytes = usage;
    wait(&mut app, 1);
    at(&mut app, 80.);
    wait(&mut app, 0);
    assert_eq!(app.world().resource::<WindowScene>().model, start);
    assert_eq!(query.iter(app.world()).count(), 0);
    app.update();
    assert!(
        app.world()
            .resource::<Assets<tileink_runtime::asset::SharedModel>>()
            .contains(&retained)
    );
    drop(retained);
    for _ in 0..3 {
        at(&mut app, 0.);
        wait(&mut app, 1);
        at(&mut app, 80.);
        wait(&mut app, 0);
        app.update();
        assert_eq!(assets(app.world()), baseline);
    }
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

#[test]
fn save_as_preserves_live_and_undo_cell_references() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let a = dir.path().join("a");
    std::fs::create_dir(&a)?;
    let mut cell = Studio::blank(Components::editor());
    cell.save_scene(a.join("yard.tkscene"))?;
    let mut s = Studio::blank(Components::editor());
    let key = WorldCell::type_path();
    s.add_component(key)?;
    let mut v = s.scene.components(0)[key].clone();
    v["scene"] = "yard.tkscene".into();
    s.write_component(key, Some(v))?;
    s.save_scene(a.join("root.tkscene"))?;
    s.edit(None, |s| s.scene.rename(0, "Main"));
    let target = dir.path().join("moved.tkscene");
    s.save_scene(&target)?;
    for step in 0..3 {
        match step {
            1 => assert!(s.undo()),
            2 => assert!(s.redo()),
            _ => {}
        }
        let rel = s.scene.components(0)[key]["scene"]
            .as_str()
            .unwrap()
            .to_owned();
        assert_eq!(
            dir.path().join(rel).canonicalize()?,
            a.join("yard.tkscene").canonicalize()?
        );
        s.save_scene(&target)?;
        let mut app = s.game_app();
        app.world_mut().insert_resource(StreamOrigin(Vec3::ZERO));
        wait(&mut app, 1);
    }
    Ok(())
}

#[test]
fn distant_proxy_swaps_atomically_and_stale_jobs_never_replace_the_near_cell() -> anyhow::Result<()>
{
    use tileink_runtime::editor::partition::CellLod;
    let dir = tempfile::tempdir()?;
    let mut detail = Studio::blank(Components::editor());
    detail.create(Kind::Cube, None)?;
    detail.save_scene(dir.path().join("far.tkscene"))?;
    detail.create(Kind::Cube, None)?;
    detail.save_scene(dir.path().join("near.tkscene"))?;
    let mut s = Studio::blank(Components::editor());
    s.create(Kind::Empty, None)?;
    s.write_component(WorldCell::type_path(),Some(serde_json::json!({"scene":"near.tkscene","half_size":[4.,4.,4.],"preload":4.,"margin":2.})))?;
    s.write_component(
        CellLod::type_path(),
        Some(serde_json::json!({"scene":"far.tkscene","range":40.,"texture_limit":128})),
    )?;
    s.save_scene(dir.path().join("main.tkscene"))?;
    let mut app = s.game_app();
    let at =
        |app: &mut bevy_app::App, x| app.world_mut().insert_resource(StreamOrigin(Vec3::X * x));
    let members = |app: &mut bevy_app::App| {
        app.world_mut()
            .query::<&CellMember>()
            .iter(app.world())
            .count()
    };
    at(&mut app, 25.);
    wait(&mut app, 1);
    let count = members(&mut app);
    assert!(count > 0);
    at(&mut app, 0.);
    app.update();
    assert_eq!(members(&mut app), count);
    wait(&mut app, 1);
    assert_eq!(members(&mut app), count + 1);
    at(&mut app, 25.);
    app.update();
    at(&mut app, 0.);
    for _ in 0..12 {
        app.update();
        assert_eq!(members(&mut app), count + 1);
    }
    at(&mut app, 25.);
    wait(&mut app, 1);
    assert_eq!(members(&mut app), count);
    at(&mut app, 70.);
    wait(&mut app, 0);
    assert_eq!(members(&mut app), 0);
    Ok(())
}

#[test]
fn authored_cell_and_proxy_paths_move_with_the_document() -> anyhow::Result<()> {
    use tileink_runtime::editor::partition::CellLod;
    let dir = tempfile::tempdir()?;
    let mut s = Studio::blank(Components::editor());
    let mut layer = Studio::blank(Components::editor());
    let assets = dir.path().join("assets");
    std::fs::create_dir(&assets)?;
    let path = assets.join("port.tkscene");
    layer.save_scene(&path)?;
    for key in [WorldCell::type_path(), CellLod::type_path()] {
        s.add_component(key)?;
        let mut v = s.scene.components(0)[key].clone();
        v["scene"] = serde_json::to_value(&path)?;
        s.write_component(key, Some(v))?;
    }
    let out = dir.path().join("world.tkscene");
    s.save_scene(&out)?;
    let document = std::fs::read_to_string(out)?;
    // Backslashes from Windows are literal filename characters on Unix.
    assert_eq!(document.matches(r#""assets/port.tkscene""#).count(), 2);
    Ok(())
}

// Repeated HLOD placements share one immutable render segment while each
// anchor retains its own transforms and gameplay entities.
#[test]
fn distant_instances_share_one_proxy_segment() -> anyhow::Result<()> {
    use tileink_runtime::editor::partition::CellLod;
    let dir = tempfile::tempdir()?;
    let mut cell = Studio::blank(Components::editor());
    cell.create(Kind::Cube, None)?;
    cell.save_scene(dir.path().join("skyline.tkscene"))?;
    let mut s = Studio::blank(Components::editor());
    for i in 0..4 {
        s.create(Kind::Empty, None)?;
        let mut pose = s.scene.pose(s.selected);
        pose.translation.x = 40. + i as f32 * 10.;
        s.scene.set_pose(s.selected, pose);
        s.write_component(WorldCell::type_path(),Some(serde_json::json!({"scene":format!("near{i}.tkscene"),"half_size":[1.,1.,1.],"preload":2.,"margin":1.})))?;
        s.write_component(
            CellLod::type_path(),
            Some(serde_json::json!({"scene":"skyline.tkscene","range":120.,"texture_limit":64})),
        )?;
    }
    s.save_scene(dir.path().join("port.tkscene"))?;
    let mut app = s.game_app();
    app.world_mut().insert_resource(StreamOrigin(Vec3::ZERO));
    wait(&mut app, 4);
    let frame = app.world().resource::<RenderFrame>();
    assert_eq!(frame.segments.len(), 1);
    assert_eq!(
        frame
            .instances
            .iter()
            .filter(|i| i.segment == Some(0))
            .count(),
        8
    );
    // Fill the table exactly. A texture change that splits one proxy
    // would publish a second table despite keeping its local size.
    let proxy = frame.segments[0].clone();
    let w = app.world_mut();
    let base = w.resource::<WindowScene>().model.clone();
    {
        let mut assets = w.resource_mut::<Assets<tileink_runtime::asset::SharedModel>>();
        let materials = &mut assets.get_mut(&base).unwrap().materials;
        materials.resize(
            tileink::scene3d::pbr::MAX_MATERIALS - proxy.materials.len(),
            proxy.materials[0].clone(),
        );
    }
    let id = w
        .query_filtered::<Entity, With<CellLod>>()
        .iter(w)
        .next()
        .unwrap();
    w.get_mut::<CellLod>(id).unwrap().texture_limit = 128;
    let members = |w: &mut World| {
        w.query_filtered::<Entity, With<CellMember>>()
            .iter(w)
            .collect::<Vec<_>>()
    };
    let before = members(w);
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        app.update();
        let w = app.world_mut();
        assert_eq!(w.resource::<RenderFrame>().segments.len(), 1);
        assert_eq!(members(w), before);
        if let Some(CellState::Failed(err)) = w.get::<CellState>(id) {
            assert!(err.contains("capacity"));
            break;
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(4));
    }
    Ok(())
}
