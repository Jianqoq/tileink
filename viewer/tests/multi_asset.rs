use anyhow::Result;
use std::{
    fs,
    path::{Path, PathBuf},
};
use tileink_runtime::{
    editor::{Import, Loaded},
    studio::Studio,
};
#[path = "../../tests/support/graphics.rs"]
mod graphics;

/// Exercise device replacement with the previous scene frame still queued.
/// The active document may need a new atlas on import, undo and redo.
#[test]
fn live_device_import_undo_redo_and_reflected_light()
-> std::result::Result<(), Box<dyn std::error::Error>> {
    use bevy_reflect::TypePath;
    use glam::Vec3;
    use tileink_runtime::editor::PointEmitter;
    let dir = tempfile::tempdir()?;
    let model = triangle(dir.path(), "live", [250, 140, 70, 255])?;
    let ctx = graphics::context()?;
    let mut studio = Studio::default();
    let pixels = |studio: &mut Studio| -> std::result::Result<_, Box<dyn std::error::Error>> {
        let frame = studio.render(&ctx, [320, 240])?;
        studio.finish_frame()?;
        Ok(frame.readback()?.readback()?.pixels)
    };
    let initial = pixels(&mut studio)?;
    let _pending = studio.render(&ctx, [320, 240])?;
    studio.import(Import::read(model)?)?;
    let imported = pixels(&mut studio)?;
    assert_ne!(initial, imported);
    assert!(studio.undo());
    assert_eq!(initial, pixels(&mut studio)?);
    assert!(studio.redo());
    assert_eq!(imported, pixels(&mut studio)?);
    let i = studio.selected;
    let mut pose = studio.scene.pose(i);
    pose.translation = Vec3::new(1.5, 1., 1.5);
    studio.edit(None, |s| s.scene.set_pose(i, pose));
    let ambient = pixels(&mut studio)?;
    studio.reset_history();
    assert!(
        ambient == pixels(&mut studio)?,
        "discrete placement inherited the previous subpixel jitter and coverage"
    );
    studio.add_component(PointEmitter::type_path())?;
    assert_ne!(ambient, pixels(&mut studio)?);
    assert!(studio.undo());
    assert_eq!(ambient, pixels(&mut studio)?);
    ctx.check_validation()?;
    Ok(())
}
fn triangle(dir: &Path, name: &str, color: [u8; 4]) -> Result<PathBuf> {
    let folder = dir.join(name);
    fs::create_dir_all(&folder)?;
    let file = folder.join("piece.obj");
    fs::write(
        &file,
        "mtllib piece.mtl\no Piece\nv -1 -1 0\nv 1 -1 0\nv 0 1 0\nvt 0 0\nvt 1 0\nvt 0.5 1\nusemtl paint\nf 1/1 2/2 3/3\n",
    )?;
    fs::write(
        folder.join("piece.mtl"),
        "newmtl paint\nKd 1 1 1\nmap_Kd color.png\n",
    )?;
    image::RgbaImage::from_pixel(2, 2, image::Rgba(color)).save(folder.join("color.png"))?;
    Ok(file)
}
#[test]
fn assets_with_identical_names_keep_distinct_images_materials_and_history() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let a = triangle(dir.path(), "red", [255, 0, 0, 255])?;
    let b = triangle(dir.path(), "green", [0, 255, 0, 255])?;
    let mut s = Loaded::open(a)?.activate();
    let previous = s.scene.entity(0);
    s.import(Import::read(&b)?)?;
    assert_eq!(s.scene.entity(0), previous);
    assert_eq!(s.asset_count(), 2);
    assert_eq!(s.scene.parent(2), Some(1));
    assert_eq!(s.entity_asset(2), 1);
    let check = |s: &Studio| {
        assert_eq!(s.model.images.len(), 2);
        for i in 0..2 {
            let mid = s.model.primitives[i].material;
            let map = s.model.materials[mid].maps.iter().flatten().next().unwrap();
            assert_eq!(map.image, i);
            assert_eq!(s.model.images[i].rgba8(0).unwrap().get_pixel(0, 0)[i], 255);
        }
    };
    check(&s);
    assert!(s.undo());
    assert_eq!(s.asset_count(), 1);
    assert_eq!(s.model.images.len(), 1);
    assert!(!s.dirty());
    assert!(s.redo());
    check(&s);
    s.import(Import::read(&b)?)?;
    assert_eq!(s.asset_count(), 2);
    assert_eq!(s.scene.len(), 5);
    check(&s);
    let project = dir.path().join("scene.tkscene");
    s.save_scene(&project)?;
    let doc: serde_json::Value = serde_json::from_slice(&fs::read(&project)?)?;
    assert_eq!(
        Path::new(doc["imports"][0].as_str().unwrap()),
        Path::new("green").join("piece.obj")
    );
    let reopened = Loaded::open(&project)?.activate();
    assert_eq!(s.scene.snapshot(), reopened.scene.snapshot());
    check(&reopened);
    s.delete_selected()?;
    assert_eq!(s.scene.len(), 3);
    assert!(s.undo());
    assert_eq!(s.scene.len(), 5);
    assert!(s.undo() && s.undo());
    s.place_asset(0)?;
    assert!(!s.redo());
    assert_eq!(s.asset_count(), 1);
    Ok(())
}
#[test]
fn missing_asset_never_replaces_last_good_project() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let file = triangle(dir.path(), "sample", [0, 0, 255, 255])?;
    let mut s = Studio::default();
    s.import(Import::read(&file)?)?;
    let project = dir.path().join("scene.tkscene");
    s.save_scene(&project)?;
    let before = fs::read(&project)?;
    fs::rename(file, dir.path().join("renamed.obj"))?;
    assert!(Loaded::open(&project).is_err());
    assert!(s.save_scene(&project).is_err());
    assert_eq!(before, fs::read(&project)?);
    Ok(())
}
