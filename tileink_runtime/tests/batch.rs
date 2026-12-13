use tileink_runtime::{
    bevy_tileink::RenderFrame,
    editor::{Batch, Components, Kind, Loaded},
    studio::Studio,
};

#[test]
fn subtree_union_search_and_undo_are_atomic() -> anyhow::Result<()> {
    let mut s = Studio::blank(Components::editor());
    s.create(Kind::Cube, None)?;
    s.create(Kind::Sphere, Some(1))?;
    s.create(Kind::Cube, None)?;
    assert_eq!(s.search_entities(" CUbE "), vec![1, 3]);
    assert_eq!(
        s.search_entities(&format!("#{}", s.scene.object(2).id)),
        vec![2]
    );
    let initial = s.scene.snapshot();
    let copies = s.batch(&[1, 2, 3, 1], Batch::Duplicate)?;
    assert_eq!(copies, vec![4, 5, 6]);
    assert_eq!(s.scene.parent(5), Some(4));
    assert_eq!(s.scene.pose(5), s.scene.pose(2));
    assert!(s.undo());
    assert_eq!(s.scene.snapshot(), initial);
    assert!(s.batch(&[0, 1, 2, 3], Batch::Delete).is_err());
    assert!(s.batch(&[1, usize::MAX], Batch::Visible(false)).is_err());
    assert_eq!(s.scene.snapshot(), initial);
    s.batch(&[1, 2], Batch::Delete)?;
    assert_eq!(s.scene.len(), 2);
    assert!(s.undo());
    assert_eq!(s.scene.snapshot(), initial);
    Ok(())
}
#[test]
fn assignments_are_instance_local_persistent_and_rebased_in_prefabs() -> anyhow::Result<()> {
    let mut s = Studio::default();
    s.create(Kind::Cube, None)?;
    let cube = s.selected;
    s.duplicate()?;
    let other = s.selected;
    let source = s.material().unwrap();
    assert_ne!(source, 0);
    assert!(s.batch(&[cube], Batch::Material(Some(usize::MAX))).is_err());
    s.batch(&[cube], Batch::Material(Some(0)))?;
    assert_eq!(s.material(), Some(0));
    assert_eq!(s.scene.material_override(other), None);
    s.scene.update();
    let frame = s.scene.world().resource::<RenderFrame>();
    assert_eq!(
        frame
            .instances
            .iter()
            .find(|i| i.id == s.scene.object(cube).id)
            .unwrap()
            .material,
        Some(0)
    );
    assert!(s.undo() && s.scene.material_override(cube).is_none() && s.redo());
    let dir = tempfile::tempdir()?;
    let scene = dir.path().join("slots.tkscene");
    s.save_scene(&scene)?;
    assert_eq!(Loaded::open(scene)?.activate().material(), Some(0));
    let prefab = dir.path().join("brass.tkprefab");
    s.create_prefab(&prefab)?;
    let mut temp = Studio::blank(Components::editor());
    temp.create(Kind::Sphere, None)?;
    temp.instantiate_prefab(&prefab)?;
    let m = temp.material().unwrap();
    assert!(m > 0);
    assert_eq!(temp.model.material_names[m], s.model.material_names[0]);
    temp.batch(&[temp.selected], Batch::Material(None))?;
    assert_ne!(temp.material(), Some(m));
    Ok(())
}
