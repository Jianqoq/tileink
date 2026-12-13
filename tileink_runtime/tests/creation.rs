use glam::Vec3;
use tileink_runtime::{
    editor::{Components, Kind, Loaded},
    studio::Studio,
};

#[test]
fn new_root_geometry_is_visible_next_to_existing_meshes() -> anyhow::Result<()> {
    let mut s = Studio::blank(Components::editor());
    s.create(Kind::Cube, None)?;
    s.create(Kind::Cube, None)?;
    assert_eq!(s.scene.pose(1).translation, Vec3::ZERO);
    assert!(s.scene.pose(2).translation.x > 1.);
    s.create(Kind::Cube, Some(1))?;
    assert_eq!(s.scene.pose(3).translation, Vec3::ZERO);
    Ok(())
}

#[test]
fn procedural_nodes_roundtrip_through_mounts_and_history() -> anyhow::Result<()> {
    let mut s = Studio::blank(Components::editor());
    for kind in Kind::ALL {
        s.create(kind, Some(0))?;
    }
    assert_eq!(s.model.primitives.len(), 4);
    assert!(s.undo() && s.undo() && s.redo() && s.redo());
    s.create(Kind::Cube, None)?;
    assert_eq!(s.model.primitives.len(), 4);
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("new.tkscene");
    s.save_scene(&path)?;
    let mut reopened = Loaded::open(path)?.activate();
    assert_eq!(s.scene.snapshot(), reopened.scene.snapshot());
    reopened.apply_reload(reopened.sources().decode(true, false)?)?;
    reopened.scene.update();
    let f = reopened
        .scene
        .world()
        .resource::<bevy_tileink::RenderFrame>();
    assert_eq!(f.lights.len(), 1);
    assert!(f.native_camera.is_some());
    Ok(())
}
#[test]
fn restart_preserves_unsaved_edits_without_overwriting_disk() -> anyhow::Result<()> {
    let mut s = Studio::default();
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("original.tkscene");
    s.save_scene(&file)?;
    let bytes = std::fs::read(&file)?;
    s.create(Kind::Sphere, None)?;
    s.camera.yaw += 0.5;
    s.checkpoint(dir.path())?;
    let reopened = Studio::resume(dir.path(), Components::editor())?;
    assert!(s.dirty() && reopened.dirty());
    assert_eq!(s.camera, reopened.camera);
    assert_eq!(s.path, reopened.path);
    assert_eq!(s.scene.snapshot(), reopened.scene.snapshot());
    assert_eq!(bytes, std::fs::read(&file)?);
    Ok(())
}
#[test]
fn reparent_preserves_descendants_and_rejects_cycles() -> anyhow::Result<()> {
    let mut s = Studio::blank(Components::editor());
    s.create(Kind::Cube, Some(0))?;
    s.create(Kind::Sphere, Some(1))?;
    s.create(Kind::Empty, None)?;
    let mut pose = s.scene.pose(3);
    pose.translation = Vec3::X;
    s.scene.set_pose(3, pose);
    s.scene.update();
    let start = s.scene.snapshot();
    let before = s.scene.global(2);
    s.reparent(1, Some(3))?;
    assert_eq!(s.scene.parent(2), Some(1));
    assert_eq!(s.scene.global(3), before);
    assert!(s.reparent(1, Some(3)).is_err());
    assert!(s.reparent(3, Some(3)).is_err());
    assert!(s.undo());
    assert_eq!(s.scene.snapshot(), start);
    Ok(())
}
