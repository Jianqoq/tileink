//! The same Bevy scene and edit commands drive both the viewport and documents.
use anyhow::Result;
use bevy_transform::components::GlobalTransform;
use glam::{Mat4, Quat, Vec2, Vec3};
use std::fs;
use tileink_runtime::{
    editor::Loaded,
    studio::{Filter, Studio},
};

#[test]
fn bevy_propagates_hierarchy_and_clones_subtrees() -> Result<()> {
    let mut model = Studio::default().model;
    model.nodes[1].parent = Some(0);
    model.nodes[1].local = Mat4::from_translation(Vec3::X);
    let mut s = Studio::new(model);
    let original = s.scene.entity(1);
    let mut pose = s.scene.pose(0);
    pose.rotation = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
    s.edit(None, |s| s.scene.set_pose(0, pose));
    s.scene.update();
    let global = s.scene.world().get::<GlobalTransform>(original).unwrap();
    assert!(global.translation().abs_diff_eq(-Vec3::Z, 1e-5));
    let n = s.scene.len();
    s.duplicate()?;
    assert_eq!(s.selected, n);
    assert_eq!(s.scene.len(), n + 2);
    assert_eq!(s.scene.parent(n + 1), Some(n));
    assert_eq!(s.scene.object(n + 1).source, 1);
    assert_eq!(s.material_users(s.material().unwrap()), 2);
    assert_ne!(s.scene.object(n + 1).id, s.scene.object(1).id);
    s.edit(None, |s| s.scene.toggle(n));
    assert!(!s.effective_visibility()[n + 1] && s.effective_visibility()[1]);
    s.delete_selected()?;
    assert_eq!(s.scene.len(), n);
    assert!(s.undo() && s.undo() && s.undo());
    assert_eq!(s.scene.len(), n);
    assert_eq!(s.scene.entity(1), original);
    assert!(s.redo());
    assert_eq!(s.scene.parent(n + 1), Some(n));
    Ok(())
}

#[test]
fn picking_respects_camera_and_visibility() {
    let mut s = Studio::default();
    let middle = Vec2::splat(0.5);
    assert!(s.pick(middle).is_none());
    s.size = [720, 540];
    s.focus(false);
    assert!(s.pick(Vec2::splat(-0.01)).is_none());
    assert_eq!(s.pick(middle), Some(0));
    s.edit(None, |s| s.scene.toggle(0));
    assert_ne!(s.pick(middle), Some(0));
    assert!(s.undo());
    assert_eq!(s.pick(middle), Some(0));
}

#[test]
fn slider_coalescing_stops_at_save_and_branch() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("demo.tkscene");
    let mut s = Studio::default();
    let original = s.settings.exposure;
    for exposure in [1.3, 1.6] {
        s.edit(Some("Exposure"), |s| s.settings.exposure = exposure);
    }
    assert!(s.dirty() && s.undo());
    assert_eq!(s.settings.exposure, original);
    assert!(!s.dirty() && s.redo());
    s.save_scene(&path)?;
    s.edit(Some("Exposure"), |s| s.settings.exposure = 2.0);
    assert!(s.undo() && !s.dirty());
    assert_eq!(s.settings.exposure, 1.6);
    s.duplicate()?;
    s.edit(None, |s| {
        s.settings.filter = Filter::Fsr;
        s.model.materials[0].metallic = 0.75;
    });
    assert!(s.dirty() && !s.redo());
    s.save_scene(&path)?;
    let reopened = Loaded::open(&path)?.activate();
    assert_eq!(reopened.scene.snapshot(), s.scene.snapshot());
    assert_eq!(reopened.selected, s.selected);
    assert_eq!(reopened.settings, s.settings);
    assert_eq!(reopened.model.materials[0].metallic, 0.75);
    assert!(!reopened.dirty());
    Ok(())
}

#[test]
fn projects_reference_assets_and_reject_invalid_edits() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("model.obj");
    let input = "o Triangle\nv 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n";
    fs::write(&path, input)?;
    let mut s = Loaded::open(&path)?.activate();
    assert!(s.delete_selected().is_err());
    assert!(!s.dirty());
    assert!(s.save_scene(&path).is_err());
    assert_eq!(fs::read_to_string(&path)?, input);
    let doc = dir.path().join("test.tkscene");
    s.save_scene(&doc)?;
    let valid = fs::read(&doc)?;
    let original: serde_json::Value = serde_json::from_slice(&valid)?;
    assert_eq!(original["model"], "model.obj");
    let reopened = Loaded::open(&doc)?.activate();
    assert_eq!(reopened.model.name, s.model.name);
    s.edit(None, |s| s.settings.scale = f32::NAN);
    assert!(s.save_scene(&doc).is_err());
    assert!(s.dirty());
    assert_eq!(fs::read(&doc)?, valid);
    for (key, value) in [
        ("/version", 99),
        ("/scene/nodes/0/parent", 1),
        ("/scene/nodes/0/scale/0", 0),
        ("/scene/selected", 999),
    ] {
        let mut bad = original.clone();
        *bad.pointer_mut(key).unwrap() = value.into();
        fs::write(&doc, serde_json::to_vec(&bad)?)?;
        assert!(Loaded::open(&doc).is_err(), "{key}");
    }
    Ok(())
}

#[test]
fn in_memory_models_cannot_silently_reopen_as_the_builtin_scene() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut s = Studio::new(Studio::default().model);
    assert!(s.save_scene(dir.path().join("unknown.tkscene")).is_err());
    assert!(s.scene.duplicate(usize::MAX, Vec3::ZERO).is_err());
    assert!(s.scene.remove(usize::MAX).is_err());
    Ok(())
}
