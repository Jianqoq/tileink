use tileink_runtime::{
    editor::{Components, Kind, Loaded},
    studio::Studio,
};
#[test]
fn prefab_merge_preserves_overrides_after_reopening() -> anyhow::Result<()> {
    let mut s = Studio::blank(Components::editor());
    s.create(Kind::Cube, None)?;
    s.create(Kind::Sphere, Some(1))?;
    s.selected = 1;
    let d = tempfile::tempdir()?;
    let p = d.path().join("pair.tkprefab");
    s.create_prefab(&p)?;
    assert!(s.create_prefab(&p).is_err());
    s.instantiate_prefab(&p)?;
    s.edit(None, |s| {
        let mut pose = s.scene.pose(4);
        pose.translation.x = 2.;
        s.scene.set_pose(4, pose);
    });
    let doc = d.path().join("main.tkscene");
    s.save_scene(&doc)?;
    let mut s = Loaded::open(doc)?.activate();
    s.selected = 2;
    s.edit(None, |s| {
        let mut pose = s.scene.pose(2);
        pose.translation.y = 3.;
        s.scene.set_pose(2, pose);
        s.scene.rename(2, "Updated");
    });
    s.publish_prefab()?;
    assert_eq!(s.scene.name(4), "Updated");
    assert_eq!(s.scene.pose(4).translation.to_array(), [2., 3., 0.]);
    assert!(s.undo());
    assert_eq!(s.scene.name(4), "Sphere");
    s.sync_prefab(&p)?;
    assert_eq!(s.scene.name(4), "Updated");
    let mut other = Studio::default();
    other.instantiate_prefab(&p)?;
    assert_eq!(other.asset_count(), 3);
    assert!(other.undo());
    assert_eq!(other.asset_count(), 1);
    assert!(other.redo());
    assert_eq!(other.asset_count(), 3);
    Ok(())
}
#[test]
fn merge_preserves_independently_added_components() -> anyhow::Result<()> {
    use bevy_reflect::TypePath;
    let mut s = Studio::blank(Components::editor());
    s.create(Kind::Cube, None)?;
    let dir = tempfile::tempdir()?;
    let p = dir.path().join("unit.tkprefab");
    s.create_prefab(&p)?;
    s.instantiate_prefab(&p)?;
    s.selected = 2;
    s.add_component(tileink_runtime::editor::Annotation::type_path())?;
    s.selected = 1;
    s.add_component(tileink_runtime::game::Spin::type_path())?;
    s.publish_prefab()?;
    assert_eq!(s.scene.components(2).len(), 2);
    Ok(())
}
#[test]
fn prepared_prefab_needs_no_file_access_when_committed() -> anyhow::Result<()> {
    use tileink_runtime::editor::PreparedPrefab;
    let dir = tempfile::tempdir()?;
    let source = dir.path().join("shape.obj");
    let prefab = dir.path().join("shape.tkprefab");
    std::fs::write(&source, "o shape\nv 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n")?;
    Loaded::open(&source)?.activate().create_prefab(&prefab)?;
    let job = std::thread::spawn(move || PreparedPrefab::read(&prefab))
        .join()
        .unwrap()?;
    std::fs::remove_file(&source)?;
    let mut scene = Studio::blank(Components::editor());
    scene.insert_prefab(job)?;
    assert_eq!(scene.asset_count(), 2);
    assert!(scene.undo());
    assert_eq!(scene.asset_count(), 1);
    Ok(())
}

#[test]
fn invalid_template_is_atomic() -> anyhow::Result<()> {
    let mut s = Studio::default();
    let d = tempfile::tempdir()?;
    let path = d.path().join("broken.tkprefab");
    s.create_prefab(&path)?;
    let mut doc: serde_json::Value = serde_json::from_reader(std::fs::File::open(&path)?)?;
    doc["nodes"][0]["source"] = 9999.into();
    std::fs::write(&path, serde_json::to_vec(&doc)?)?;
    assert!(s.instantiate_prefab(&path).is_err());
    assert_eq!(s.asset_count(), 1);
    Ok(())
}
#[test]
fn nested_instances_update_in_place_and_refuse_reference_cycles() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let outer = dir.path().join("town.tkprefab");
    let inner = dir.path().join("lamp.tkprefab");
    let mut s = Studio::blank(Components::editor());
    s.create(Kind::Empty, None)?;
    s.create(Kind::Sphere, Some(1))?;
    s.create_prefab(&inner)?;
    s.selected = 1;
    s.create_prefab(&outer)?;
    let mut other = Studio::default();
    other.instantiate_prefab(&outer)?;
    let i = other.selected + 1;
    other.selected = i;
    assert_eq!(other.prefab_path(), Some(inner.canonicalize()?.as_path()));
    s.selected = 2;
    s.edit(None, |s| s.scene.rename(2, "Revised lamp"));
    s.publish_prefab()?;
    other.sync_prefab(&inner)?;
    assert_eq!(other.scene.name(i), "Revised lamp");
    other.instantiate_prefab(&outer)?;
    assert_eq!(other.scene.name(other.selected + 1), "Revised lamp");
    let mut data: serde_json::Value = serde_json::from_slice(&std::fs::read(&outer)?)?;
    data["nested"][0]["file"] = "town.tkprefab".into();
    std::fs::write(&outer, serde_json::to_vec(&data)?)?;
    let old = other.scene.snapshot();
    assert!(other.instantiate_prefab(&outer).is_err());
    assert_eq!(old, other.scene.snapshot());
    Ok(())
}

#[test]
fn invalid_prefab_expansion_never_replaces_files() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut s = Studio::blank(Components::editor());
    for i in 1..=32 {
        s.create(Kind::Empty, Some(i - 1))?;
    }
    for i in (1..=32).rev() {
        s.selected = i;
        s.create_prefab(&dir.path().join(format!("{i}.tkprefab")))?;
    }
    s.selected = 0;
    let extra = dir.path().join("overflow.tkprefab");
    assert!(s.create_prefab(&extra).is_err());
    assert!(!extra.exists());
    s.selected = 1;
    let top = dir.path().join("1.tkprefab");
    let original = std::fs::read(&top)?;
    std::fs::remove_file(dir.path().join("2.tkprefab"))?;
    s.edit(None, |s| s.scene.rename(1, "Should not be published"));
    assert!(s.publish_prefab().is_err());
    assert_eq!(std::fs::read(top)?, original);
    Ok(())
}
