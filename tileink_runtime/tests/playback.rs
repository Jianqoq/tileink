use bevy_app::FixedUpdate;
use bevy_ecs::prelude::*;
use bevy_tileink::RenderFrame;
use std::time::Duration;
use tileink_runtime::{
    playback::{Mode, Playback},
    studio::Studio,
};
#[test]
fn state_machine_freezes_time_and_preserves_the_authoring_world() {
    let mut s = Studio::default();
    s.edit(None, |s| s.scene.rename(0, "Unsaved"));
    s.duplicate().unwrap();
    assert!(s.undo());
    let selection = s.selected;
    let original = s.scene.snapshot();
    let id = s.scene.world().id();
    let mut p = Playback::default();
    assert!(
        !p.pause() && !p.resume() && !p.step() && !p.stop() && !p.advance(Duration::from_secs(1))
    );
    assert!(p.play(&s));
    assert!(!p.play(&s) && !p.step());
    assert_ne!(p.world().unwrap().id(), id);
    assert_eq!(p.ticks(), 0);
    assert!(p.advance(Duration::from_millis(44)));
    assert_eq!(p.ticks(), 2);
    let matrix = |p: &Playback| p.world().unwrap().resource::<RenderFrame>().instances[0].world;
    let previous = matrix(&p);
    assert!(p.pause() && !p.pause());
    assert!(!p.advance(Duration::from_secs(5)));
    assert_eq!(previous, matrix(&p));
    assert!(p.step());
    assert_eq!(p.ticks(), 3);
    assert_ne!(previous, matrix(&p));
    assert_eq!(p.mode(), Mode::Paused);
    assert!(p.resume() && !p.resume());
    p.advance(Duration::from_secs(100));
    assert!(p.ticks() <= 9);
    assert!(p.stop() && !p.stop());
    assert!(p.world().is_none());
    assert_eq!(s.scene.world().id(), id);
    assert_eq!(s.scene.snapshot(), original);
    assert_eq!(s.selected, selection);
    assert!(s.dirty() && s.redo());
    assert!(p.play(&s));
    assert_eq!(p.ticks(), 0);
    assert_eq!(
        p.world().unwrap().resource::<RenderFrame>().instances.len(),
        s.scene.len()
    );
}
#[test]
fn game_can_despawn_scene_objects_without_damaging_the_editor() {
    let s = Studio::default();
    let mut p = Playback::default();
    p.play_with(&s,|a|{
        a.add_systems(FixedUpdate,|mut c:Commands,roots:Query<Entity,(With<bevy_tileink::SceneObject>,Without<ChildOf>)>|{
            for id in &roots{c.entity(id).despawn();}
        });
    });
    p.pause();
    p.step();
    assert!(
        p.world()
            .unwrap()
            .resource::<RenderFrame>()
            .instances
            .is_empty()
    );
    assert!(p.stop());
    assert_eq!(p.mode(), Mode::Edit);
    assert_eq!(s.scene.len(), 4);
    assert!(!s.dirty());
}
