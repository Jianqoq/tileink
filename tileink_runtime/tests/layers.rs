use bevy_reflect::TypePath;
use bevy_tileink::PointEmitter;
use tileink_runtime::{
    editor::{Components, Kind, Loaded, PreparedLayer},
    studio::Studio,
};

#[test]
fn additive_documents_isolate_sources_ids_overrides_and_prefab_links() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("port.tkscene");
    let prefab = dir.path().join("beacon.tkprefab");
    let mut child = Studio::blank(Components::editor());
    child.create(Kind::Cube, Some(0))?;
    child.add_component(PointEmitter::type_path())?;
    child.create_prefab(&prefab)?;
    child.model.materials[0].color[0] = 0.17;
    child.model.materials[0].shader = Some(std::sync::Arc::new(
        "rough=0.45".parse().map_err(anyhow::Error::msg)?,
    ));
    child.save_scene(&path)?;
    let mut world = Studio::default();
    let n = world.scene.len();
    let m = world.model.materials.len();
    let load = || {
        PreparedLayer::start(path.clone(), Components::editor())
            .unwrap()
            .join()
            .unwrap()
    };
    let first = load()?;
    let second = load()?;
    std::fs::remove_file(path)?;
    world.add_layer(first)?;
    assert_eq!(world.scene.len(), n + 3);
    assert_eq!(world.scene.parent(n + 2), Some(n + 1));
    assert_eq!(world.scene.parent(n + 1), Some(n));
    assert_eq!(world.selected, n);
    assert_eq!(world.asset_count(), 2);
    assert!(world.undo());
    assert_eq!(world.asset_count(), 1);
    assert!(world.redo());
    world.selected = n + 2;
    assert_eq!(world.material(), Some(m));
    assert!(world.model.materials[m].shader.is_some());
    assert_eq!(world.prefab_path(), Some(prefab.canonicalize()?.as_path()));
    world.add_layer(second)?;
    world.model.materials[m].color[0] = 0.33;
    assert_eq!(world.model.materials[m + 1].color[0], 0.17);
    let main = dir.path().join("main.tkscene");
    world.save_scene(&main)?;
    let mut restored = Loaded::open(main)?.activate();
    assert_eq!(world.scene.snapshot(), restored.scene.snapshot());
    assert_eq!(restored.model.materials[m].color[0], 0.33);
    assert!(restored.model.materials[m + 1].shader.is_some());
    restored.delete_selected()?;
    assert_eq!(restored.scene.len(), n + 3);
    assert!(restored.undo());
    assert_eq!(restored.scene.len(), n + 6);
    Ok(())
}

#[test]
fn missing_document_never_commits_a_partial_layer() -> anyhow::Result<()> {
    let folder = tempfile::tempdir()?;
    let path = folder.path().join("missing.tkscene");
    let job = PreparedLayer::start(path, Components::editor())?;
    assert!(job.join().unwrap().is_err());
    Ok(())
}

#[test]
fn placing_a_layer_again_clones_edited_entities_not_the_raw_asset_tree() -> anyhow::Result<()> {
    let folder = tempfile::tempdir()?;
    let path = folder.path().join("tower.tkscene");
    let mut child = Studio::blank(Components::editor());
    child.create(Kind::Cube, Some(0))?;
    child.add_component(PointEmitter::type_path())?;
    child.save_scene(&path)?;
    let mut host = Studio::default();
    host.add_layer(PreparedLayer::read(&path, Components::editor())?)?;
    let start = host.scene.len();
    let original = host.scene.snapshot()[start - 1].clone();
    host.place_asset(1)?;
    let nodes = host.scene.snapshot();
    assert_eq!(nodes.len(), start + 3);
    assert_eq!(nodes[start + 2].components, original.components);
    assert_ne!(nodes[start + 2].id, original.id);
    assert_eq!(nodes[start + 2].parent, Some(nodes[start + 1].id));
    assert!(host.undo());
    host.delete_selected()?;
    assert!(host.place_asset(1).is_err());
    Ok(())
}

#[test]
fn fill_changes_the_baked_radiance() -> anyhow::Result<()> {
    let mut scene = Studio::default();
    scene.settings.intensity = 0.;
    scene.settings.fill = 0.;
    let integrate = |s: &mut Studio| -> anyhow::Result<_> {
        let pending = s.prepare_bake().integrate(3)?;
        s.commit_bake(pending)?;
        Ok(s.baked().unwrap().clone())
    };
    let black = integrate(&mut scene)?;
    scene.settings.fill = 3.;
    let filled = integrate(&mut scene)?;
    assert!(
        filled
            .texels
            .iter()
            .zip(&black.texels)
            .any(|(a, b)| a[2] > b[2])
    );
    Ok(())
}
