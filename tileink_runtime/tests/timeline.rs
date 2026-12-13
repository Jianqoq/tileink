use bevy_transform::components::Transform;
use glam::{Quat, Vec3};
use tileink_runtime::{
    editor::{Components, Kind, Loaded},
    studio::Studio,
    timeline::*,
};
fn motion() -> Animator {
    let mut a = Animator::default();
    let idle = &mut a.tracks[0];
    idle.record(
        1.,
        Transform::from_xyz(1., 0., 0.).with_rotation(Quat::from_rotation_y(1.)),
    );
    idle.record(0., Transform::IDENTITY);
    let mut step = Track::new("Step".into());
    step.record(0., Transform::from_xyz(2., 0., 0.));
    a.tracks.push(step);
    a.edges.push(Edge {
        from: 0,
        to: 1,
        trigger: "go".into(),
        fade: 0.2,
    });
    a.edges.push(Edge {
        from: 1,
        to: 0,
        trigger: String::new(),
        fade: 0.1,
    });
    a
}
#[test]
fn sorted_replacement_interpolation_and_removing_edges() {
    let mut a = motion();
    let p = a.tracks[0].sample(0.5).unwrap();
    assert!((p.translation.x - 0.5).abs() < 1e-5);
    assert!(p.rotation.abs_diff_eq(Quat::from_rotation_y(0.5), 1e-5));
    a.tracks[0].record(0., p);
    assert_eq!(a.tracks[0].keys.len(), 2);
    assert_eq!(a.tracks[0].sample(0.).unwrap(), p);
    assert!(a.validate().is_ok());
    a.edges.push(a.edges[0].clone());
    assert!(a.validate().is_err());
    assert!(a.remove(1) && a.edges.is_empty() && !a.remove(0));
    a.tracks[0].keys[1].scale = (-Vec3::ONE).into();
    assert!(a.validate().is_err());
}
#[test]
fn persisted_graph_blends_and_auto_returns_in_game_without_touching_authoring() -> anyhow::Result<()>
{
    let mut s = Studio::blank(Components::editor());
    s.create(Kind::Cube, None)?;
    let id = s.selected;
    let pose = s.scene.pose(id);
    let graph = motion();
    s.write_component(path(), Some(serde_json::to_value(&graph)?))?;
    let mut bad = graph.clone();
    bad.tracks[0].duration = 0.;
    assert!(
        s.write_component(path(), Some(serde_json::to_value(bad)?))
            .is_err()
    );
    assert!(s.undo() && s.redo());
    let dir = tempfile::tempdir()?;
    let scene = dir.path().join("animation.tkscene");
    s.save_scene(&scene)?;
    let mut game = Loaded::open(scene)?.activate().game_app();
    game.insert_resource(bevy_time::TimeUpdateStrategy::FixedTimesteps(1));
    let mut q = game.world_mut().query::<(&Transform, &mut Player)>();
    for _ in 0..15 {
        game.update();
    }
    let (t, mut player) = q.single_mut(game.world_mut())?;
    assert!((0.2..0.3).contains(&t.translation.x));
    player.trigger("go");
    for _ in 0..6 {
        game.update();
    }
    let (pose_mid, player) = q.single(game.world())?;
    assert_eq!(player.state(), 1);
    assert!((1.0..1.2).contains(&pose_mid.translation.x));
    for _ in 0..12 {
        game.update();
    }
    assert_eq!(q.single(game.world())?.0.translation.x, 2.);
    for _ in 0..54 {
        game.update();
    }
    assert_eq!(q.single(game.world())?.1.state(), 0);
    assert_eq!(s.scene.pose(id), pose);
    Ok(())
}
#[test]
fn fade_completes_even_when_target_clock_wraps() -> anyhow::Result<()> {
    let mut s = Studio::blank(Components::editor());
    s.create(Kind::Cube, None)?;
    let mut a = motion();
    a.edges.truncate(1);
    a.tracks[1].duration = 0.1;
    a.edges[0].fade = 0.1;
    s.write_component(path(), Some(serde_json::to_value(&a)?))?;
    let mut game = s.game_app();
    game.insert_resource(bevy_time::TimeUpdateStrategy::FixedTimesteps(1));
    game.update();
    let mut q = game.world_mut().query::<(&Transform, &mut Player)>();
    q.single_mut(game.world_mut())?.1.trigger("go");
    for _ in 0..9 {
        game.update();
    }
    assert_eq!(q.single(game.world())?.0.translation.x, 2.);
    Ok(())
}
#[test]
fn mirrored_targets_need_a_cut_instead_of_a_singular_fade() {
    let mut a = motion();
    a.tracks[1].keys[0].scale[0] = -1.;
    assert!(a.validate().is_err());
    for edge in &mut a.edges {
        edge.fade = 0.;
    }
    assert!(a.validate().is_ok());
}
