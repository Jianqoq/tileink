use anyhow::Result;
use bevy_ecs::prelude::Component;
use bevy_reflect::{Reflect, TypePath};
use serde_json::json;
use tileink_runtime::{
    editor::{Components, Loaded, PointEmitter},
    studio::Studio,
};

#[derive(Default, Reflect, Component, Debug, PartialEq)]
struct Health {
    current: u16,
    limits: [i32; 2],
    invulnerable: bool,
    player: String,
}
#[test]
fn registered_game_component_round_trips_across_ecs_and_document() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let scene = dir.path().join("game.tkscene");
    Studio::default().save_scene(&scene)?;
    let mut catalog = Components::editor();
    catalog.register::<Health>()?;
    assert!(catalog.register::<Health>().is_err());
    let mut s = Loaded::open_with(&scene, catalog.clone())?.activate();
    let path = Health::type_path();
    s.add_component(path)?;
    assert!(s.add_component(path).is_err());
    let valid = json!({"current":42,"limits":[0,100],"invulnerable":true,"player":"主角"});
    s.write_component(path, Some(valid.clone()))?;
    let current = |s: &Studio| {
        s.scene
            .world()
            .get::<Health>(s.scene.entity(s.selected))
            .map(|h| h.current)
    };
    assert_eq!(current(&s), Some(42));
    let mut bad = valid.clone();
    bad["current"] = json!(-7);
    assert!(s.write_component(path, Some(bad)).is_err());
    assert_eq!(current(&s), Some(42));
    assert!(s.undo());
    assert_eq!(current(&s), Some(0));
    assert!(s.redo());
    s.duplicate()?;
    assert_eq!(current(&s), Some(42));
    s.write_component(path, None)?;
    assert_eq!(current(&s), None);
    assert!(s.undo());
    s.save_scene(&scene)?;
    assert!(Loaded::open(&scene).is_err());
    let reopened = Loaded::open_with(&scene, catalog)?.activate();
    assert_eq!(reopened.scene.components(reopened.selected)[path], valid);
    Ok(())
}
#[test]
fn authored_data_cannot_remove_required_transform_components() {
    use bevy_transform::components::{GlobalTransform, Transform};
    let mut catalog = Components::editor();
    assert!(catalog.register::<Transform>().is_err());
    assert!(catalog.register::<GlobalTransform>().is_err());
}
#[test]
fn invalid_light_does_not_dirty_or_change_scene() {
    let mut s = Studio::default();
    assert!(
        s.write_component(
            PointEmitter::type_path(),
            Some(json!({"range":0.0,"color":[1,1,1],"intensity":1,"enabled":true}))
        )
        .is_err()
    );
    assert!(s.add_component("unregistered").is_err());
    assert!(!s.dirty() && !s.undo());
}
