use tileink_runtime::{
    camera::Orbit,
    editor::Loaded,
    playback::Playback,
    studio::{Filter, Studio},
};
#[test]
fn independent_cameras_and_outputs_survive_save_play_and_stop() -> anyhow::Result<()> {
    let mut s = Studio::default();
    s.prepare_view([1024, 768]);
    let game = s.game_camera();
    s.camera.yaw += 1.;
    assert_eq!(s.game_camera(), game);
    s.edit(None, |s| {
        s.game_view.camera = Some(s.camera);
        s.game_view.scale = 0.75;
        s.game_view.effects.fog = 0.25;
        s.game_view.filter = Filter::Fsr;
    });
    let source = s.game_view;
    s.camera.yaw += 2.;
    let root = tempfile::tempdir()?;
    let file = root.path().join("cameras.tkscene");
    s.save_scene(&file)?;
    let s = Loaded::open(file)?.activate();
    assert_eq!(s.game_view, source);
    assert_ne!(s.camera, s.game_camera());
    let mut app = s.game_app();
    let w = app.world_mut();
    assert_eq!(*w.query::<&Orbit>().single(w)?, s.game_camera());
    let mut play = Playback::default();
    play.play(&s);
    assert_eq!(play.settings().unwrap().scale, 0.75);
    assert_eq!(play.settings().unwrap().filter, Filter::Fsr);
    assert_eq!(play.settings().unwrap().effects.fog, 0.25);
    play.configure_view(Filter::Off, 0.5);
    assert_eq!(s.settings.scale, 1.);
    assert_eq!(s.game_view, source);
    play.stop();
    play.play(&s);
    assert_eq!(play.settings(), Some(s.game_settings()));
    Ok(())
}
#[test]
fn automatic_camera_does_not_pin_a_square_projection() {
    let s = Studio::default();
    let mut app = s.game_app();
    app.update();
    assert!(
        app.world()
            .resource::<bevy_tileink::RenderFrame>()
            .camera
            .is_none()
    );
}

#[test]
fn reject_invalid_camera_resolution_and_effects() {
    let mut s = Studio::default();
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("broken.tkscene");
    s.game_view.scale = 0.;
    assert!(s.save_scene(&file).is_err());
    s.game_view.scale = 1.;
    s.game_view.effects.bloom = -1.;
    assert!(s.save_scene(&file).is_err());
    s.game_view.effects.bloom = 0.;
    s.game_view.camera = Some(Orbit {
        radius: 0.,
        ..s.camera
    });
    assert!(s.save_scene(file).is_err());
}
#[test]
fn effects_in_the_authoring_view_do_not_change_the_game() {
    let mut s = Studio::default();
    let original = s.game_settings().effects;
    s.settings.effects.bloom = 1.;
    assert_eq!(s.game_settings().effects, original);
}
