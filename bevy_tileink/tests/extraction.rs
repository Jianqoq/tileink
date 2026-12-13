use bevy_app::{App, Update};
use bevy_ecs::prelude::*;
use bevy_tileink::{PointEmitter, RenderFrame, SceneObject, TileinkPlugin};
use bevy_transform::{TransformPlugin, components::Transform};
use glam::Vec3;
fn obj(id: u32) -> SceneObject {
    SceneObject {
        id,
        source: 0,
        visible: true,
    }
}

#[test]
fn changes_are_propagated_before_extraction_and_despawn_retires_subtree() {
    let mut app = App::new();
    app.add_plugins((TransformPlugin, TileinkPlugin));
    let world = app.world_mut();
    let root = world.spawn((obj(2), Transform::from_xyz(1., 0., 0.))).id();
    let pivot = world
        .spawn((ChildOf(root), Transform::from_xyz(0., 3., 0.)))
        .id();
    world.spawn((
        obj(1),
        PointEmitter::default(),
        Transform::from_xyz(0., 0., 4.),
        ChildOf(pivot),
    ));
    app.add_systems(Update, move |mut q: Query<&mut Transform>| {
        if let Ok(mut t) = q.get_mut(root) {
            t.translation.x += 1.;
        }
    });
    app.update();
    let frame = app.world().resource::<RenderFrame>();
    assert_eq!(frame.instances.len(), 2);
    assert_eq!(frame.instances[0].id, 1);
    assert_eq!(
        frame.instances[0].world.w_axis.truncate(),
        Vec3::new(2., 3., 4.)
    );
    assert_eq!(frame.lights.len(), 1);
    app.world_mut()
        .get_mut::<SceneObject>(root)
        .unwrap()
        .visible = false;
    app.update();
    let frame = app.world().resource::<RenderFrame>();
    assert!(frame.instances.iter().all(|o| !o.visible));
    assert!(frame.lights.is_empty());
    app.world_mut().despawn(root);
    app.update();
    assert!(app.world().resource::<RenderFrame>().instances.is_empty());
}
#[test]
fn reusing_document_identity_does_not_reuse_temporal_history() {
    let mut a = App::new();
    a.add_plugins(TileinkPlugin);
    let id = a.world_mut().spawn(obj(1)).id();
    a.update();
    let key = |a: &App| a.world().resource::<RenderFrame>().instances[0].motion_key;
    let first = key(&a);
    a.world_mut()
        .entity_mut(id)
        .insert(Name::new("same entity"));
    a.update();
    assert_eq!(key(&a), first);
    a.world_mut().despawn(id);
    let replacement = a.world_mut().spawn(obj(1)).id();
    a.update();
    assert_ne!(key(&a), first);
    let second = key(&a);
    a.world_mut()
        .get_mut::<SceneObject>(replacement)
        .unwrap()
        .source = 3;
    a.update();
    assert_ne!(key(&a), second);
}
#[test]
fn an_empty_app_can_extract_and_recover_from_camera_removal() {
    let mut app = App::new();
    app.add_plugins(TileinkPlugin);
    let id = app
        .world_mut()
        .spawn(bevy_tileink::camera::Orbit::fit((Vec3::ZERO, 2.), 1.))
        .id();
    app.update();
    assert_eq!(
        app.world().resource::<RenderFrame>().camera.unwrap().radius,
        2.
    );
    app.world_mut().despawn(id);
    app.update();
    assert!(app.world().resource::<RenderFrame>().camera.is_none());
}
