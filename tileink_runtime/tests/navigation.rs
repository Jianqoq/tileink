use bevy_reflect::TypePath;
use bevy_transform::components::Transform;
use glam::Vec3;
use serde_json::json;
use tileink_runtime::{
    editor::{Components, Kind},
    navigation::*,
    studio::Studio,
    terrain::Terrain,
};
#[test]
fn live_agents_replan_after_an_obstacle_moves_and_trace_the_active_branch() -> anyhow::Result<()> {
    let mut s = Studio::blank(Components::editor());
    s.add_terrain(Terrain::new(32, 16, 1)?)?;
    s.scene.set_pose(s.selected, Transform::IDENTITY);
    s.scene.update();
    s.add_component(WalkSurface::type_path())?;
    s.create(Kind::Empty, None)?;
    s.scene
        .set_pose(s.selected, Transform::from_xyz(-5., 0., 0.));
    s.write_component(
        Walker::type_path(),
        Some(json!({"surface":0,"target":[5.,0.],"speed":4.,"offset":0.,"active":true})),
    )?;
    s.create(Kind::Empty, None)?;
    s.scene
        .set_pose(s.selected, Transform::from_xyz(0., 0., 4.));
    s.add_component(Obstacle::type_path())?;
    let mut app = s.game_app();
    app.insert_resource(bevy_time::TimeUpdateStrategy::FixedTimesteps(1));
    app.update();
    let mut q = app.world_mut().query::<(&Walker, &Transform)>();
    let mut obs = app.world_mut().query::<(&Obstacle, &mut Transform)>();
    obs.single_mut(app.world_mut())?.1.translation = Vec3::ZERO;
    let mut avoided = false;
    for _ in 0..200 {
        app.update();
        let t = q.single(app.world())?.1.translation;
        assert!(t.length() >= 0.93);
        avoided |= t.z.abs() > 0.8;
    }
    assert!(avoided);
    assert!((q.single(app.world())?.1.translation.x - 5.).abs() < 0.01);
    let trace = app
        .world()
        .resource::<TraceLog>()
        .0
        .values()
        .next()
        .unwrap();
    assert_eq!(trace.nodes.last().unwrap().name, "Arrived");
    assert_eq!(trace.nodes[0].result, Decision::Success);
    Ok(())
}
