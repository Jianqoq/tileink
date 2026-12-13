use std::{fs, sync::mpsc, time::Duration};
use tileink_runtime::{
    editor::{Import, Loaded},
    library::{Change, Library},
    playback::Playback,
    studio::Studio,
};

fn object(scale: u32) -> String {
    format!("o sample\nv 0 0 0\nv {scale} 0 0\nv 0 1 0\nf 1 2 3\n")
}
#[test]
fn reload_cannot_remove_a_color_set_referenced_by_undo() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("triangle.obj");
    fs::write(&file, object(1))?;
    let mut s = Loaded::open(file)?.activate();
    s.model.primitives[0].colors.push(vec![[1.; 4]; 3]);
    s.color_set = 1;
    s.edit(None, |s| s.color_set = 0);
    assert!(s.apply_reload(s.sources().decode(true, false)?).is_err());
    assert!(s.undo());
    s.save_scene(dir.path().join("after.tkscene"))?;
    Ok(())
}

#[test]
fn reload_keeps_plugin_asset_when_game_switches_models() {
    use bevy_asset::Assets;
    use bevy_tileink::WindowScene;
    use tileink_runtime::asset::SharedModel;
    let s = Studio::default();
    let mut run = Playback::default();
    run.play_with(&s, |app| {
        let w = app.world_mut();
        let mut model = s.model.clone();
        model.name = "Owned by plugin".into();
        let other = w.resource_mut::<Assets<SharedModel>>().add(model);
        w.resource_mut::<WindowScene>().model = other;
    });
    run.reload_assets(&s);
    let w = run.world().unwrap();
    assert_eq!(
        w.resource::<Assets<SharedModel>>()
            .get(&w.resource::<WindowScene>().model)
            .unwrap()
            .name,
        "Owned by plugin"
    );
}

#[test]
fn material_source_updates_survive_save_and_undo_without_erasing_overrides() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("a.obj");
    let mat = dir.path().join("a.mtl");
    let scene = dir.path().join("a.tkscene");
    fs::write(&file, format!("mtllib a.mtl\nusemtl paint\n{}", object(1)))?;
    fs::write(&mat, "newmtl paint\nKd 0.25 0.5 0.25\n")?;
    let mut s = Loaded::open(&file)?.activate();
    let id = s
        .model
        .material_names
        .iter()
        .position(|v| v == "paint")
        .unwrap();
    s.edit(None, |s| s.model.materials[id].color[1] = 0.8);
    fs::write(&mat, "newmtl paint\nKd 0.45 0.8 0.25\n")?;
    s.apply_reload(s.sources().decode(true, false)?)?;
    s.save_scene(&scene)?;
    fs::write(&mat, "newmtl paint\nKd 0.75 0.25 0.25\n")?;
    s.apply_reload(s.sources().decode(true, false)?)?;
    assert_eq!(&s.model.materials[id].color[..2], &[0.75, 0.8]);
    assert!(s.undo());
    assert_eq!(&s.model.materials[id].color[..2], &[0.75, 0.25]);
    let reopened = Loaded::open(&scene)?.activate();
    assert_eq!(&reopened.model.materials[id].color[..2], &[0.75, 0.8]);
    Ok(())
}
#[test]
fn watches_actual_dependencies_across_material_replacement() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("triangle.obj");
    let first = dir.path().join("coat.data");
    let second = dir.path().join("second");
    let model = |mtl: &str| format!("mtllib {mtl}\nusemtl paint\n{}", object(1));
    let material = "newmtl paint\nKd 0.4 0.5 0.6\n";
    fs::write(&first, material)?;
    fs::write(&second, material)?;
    fs::write(&file, model("coat.data"))?;
    let mut s = Loaded::open(&file)?.activate();
    let (tx, rx) = mpsc::channel();
    let library = Library {
        assets: None,
        sources: s.sources(),
    };
    let _guard = library.watch(move |event| {
        let _ = tx.send(event);
    })?;
    let apply = |s: &mut Studio| -> anyhow::Result<()> {
        let Change::Assets(candidate) = rx.recv_timeout(Duration::from_secs(3))? else {
            anyhow::bail!("expected asset change")
        };
        s.apply_reload(*candidate)?;
        Ok(())
    };
    fs::write(&first, "newmtl paint\nKd 0.2 0.3 0.4\n")?;
    apply(&mut s)?;
    fs::write(&file, model("second"))?;
    apply(&mut s)?;
    fs::write(&first, material)?;
    fs::write(dir.path().join("unrelated.ktx2"), [])?;
    assert!(rx.recv_timeout(Duration::from_millis(400)).is_err());
    fs::write(&second, "newmtl paint\nKd 0.1 0.2 0.3\n")?;
    apply(&mut s)?;
    assert!(s.model.materials.iter().any(|m| m.color[0] == 0.1));
    Ok(())
}

#[test]
fn watch_debounces_saves_and_preserves_world_on_failure() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let sub = dir.path().join("nested");
    fs::create_dir(&sub)?;
    let file = sub.join("triangle.obj");
    fs::write(&file, object(1))?;
    fs::write(sub.join("ignored.txt"), "text")?;
    let mut s = Loaded::open(&file)?.activate();
    s.duplicate()?;
    let selected = s.scene.entity(s.selected);
    let library = Library {
        sources: s.sources(),
        assets: Some(dir.path().canonicalize()?),
    };
    assert_eq!(library.files()?, [file.canonicalize()?]);
    let (tx, rx) = mpsc::channel();
    let _guard = library.watch(move |event| {
        let _ = tx.send(event);
    })?;
    let next = || -> anyhow::Result<Change> {
        loop {
            let event = rx.recv_timeout(Duration::from_secs(5))?;
            if !matches!(event, Change::Files(_)) {
                return Ok(event);
            }
        }
    };
    fs::write(&file, "invalid")?;
    assert!(matches!(next()?, Change::Error(_)));
    assert_eq!(s.scene.entity(s.selected), selected);
    fs::write(&file, object(2))?;
    fs::write(&file, object(3))?;
    let Change::Assets(reload) = next()? else {
        panic!("expected a valid replacement")
    };
    let plan = s.apply_reload(*reload)?.unwrap();
    assert_eq!(plan.mesh_count(), 1);
    assert!(!plan.replaces_atlas());
    assert!(s.dirty());
    assert_eq!(s.scene.entity(s.selected), selected);
    assert!(s.undo());
    assert!(s.redo());
    Ok(())
}

#[test]
fn stale_and_incompatible_changes_are_atomic_and_play_keeps_time() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("a.obj");
    fs::write(&file, object(1))?;
    let mut s = Studio::default();
    let stale = s.sources().decode(true, false)?;
    s.import(Import::read(&file)?)?;
    assert!(s.apply_reload(stale).is_err());
    let mut game = Playback::default();
    game.play(&s);
    game.advance(Duration::from_millis(55));
    let ticks = game.ticks();
    fs::write(&file, object(1).replace("sample", "other"))?;
    let changed = s.sources().decode(true, false)?;
    assert!(s.apply_reload(changed).is_err());
    fs::write(&file, object(4))?;
    let changed = s.sources().decode(true, false)?;
    assert_eq!(s.apply_reload(changed)?.unwrap().mesh_count(), 1);
    game.reload_assets(&s);
    assert_eq!(game.ticks(), ticks);
    assert!(s.undo());
    assert_eq!(s.asset_count(), 1);
    assert!(s.redo());
    assert_eq!(s.asset_count(), 2);
    Ok(())
}
#[test]
fn detached_mesh_survives_sidecar_count_changes_in_both_directions() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("triangle.gltf");
    let data = [0f32, 0., 0., 1., 0., 0., 0., 1., 0.];
    fs::write(
        dir.path().join("tri.bin"),
        data.into_iter()
            .flat_map(f32::to_le_bytes)
            .collect::<Vec<_>>(),
    )?;
    let save = |uri: &str| {
        fs::write(&file,serde_json::json!({
       "asset":{"version":"2.0"},"buffers":[{"uri":uri,"byteLength":36}],
       "bufferViews":[{"buffer":0,"byteLength":36}],
       "accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,1,0]}],
       "meshes":[{"primitives":[{"attributes":{"POSITION":0}}]}],
       "nodes":[{"mesh":0}],"scenes":[{"nodes":[0]}],"scene":0
    }).to_string())
    };
    save("tri.bin")?;
    let mut s = Loaded::open(&file)?.activate();
    let sidecars = s.model.dependencies.clone();
    assert!(!sidecars.is_empty());
    s.create(tileink_runtime::editor::Kind::Cube, None)?;
    assert!(s.undo());
    for uri in [
        "data:application/octet-stream;base64,AAAAAAAAAAAAAAAAAACAPwAAAAAAAAAAAAAAAAAAgD8AAAAA",
        "tri.bin",
    ] {
        save(uri)?;
        s.apply_reload(s.sources().decode(true, false)?)?;
        let expected = s.model.dependencies.clone();
        assert_eq!(expected == sidecars, uri == "tri.bin");
        assert!(s.redo() && s.undo());
        assert_eq!(s.model.dependencies, expected);
    }
    Ok(())
}
#[test]
fn removing_a_mesh_cannot_orphan_material_overrides_in_history() -> anyhow::Result<()> {
    use tileink_runtime::editor::Batch;
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("shared.gltf");
    let save = |mesh: bool| {
        fs::write(&file,serde_json::json!({
       "asset":{"version":"2.0"},
       "buffers":[{"uri":"data:application/octet-stream;base64,AAAAAAAAAAAAAAAAAACAPwAAAAAAAAAAAAAAAAAAgD8AAAAA","byteLength":36}],
       "bufferViews":[{"buffer":0,"byteLength":36}],
       "accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,1,0]}],
       "meshes":[{"primitives":[{"attributes":{"POSITION":0}}]}],
       "nodes":[if mesh{serde_json::json!({"name":"A","mesh":0})}else{serde_json::json!({"name":"A"})},{"name":"B","mesh":0}],
       "scenes":[{"nodes":[0,1]}],"scene":0
    }).to_string())
    };
    save(true)?;
    let mut s = Loaded::open(&file)?.activate();
    s.batch(&[0], Batch::Material(Some(0)))?;
    save(false)?;
    assert!(s.apply_reload(s.sources().decode(true, false)?).is_err());
    assert!(s.undo());
    assert!(s.apply_reload(s.sources().decode(true, false)?).is_err());
    assert!(s.redo());
    s.batch(&[0], Batch::Material(None))?;
    assert!(s.apply_reload(s.sources().decode(true, false)?).is_err());
    Ok(())
}
