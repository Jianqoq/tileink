use bevy_ecs::prelude::*;
use bevy_reflect::TypePath;
use bevy_transform::components::Transform;
use glam::{Vec2, Vec3};
use serde_json::json;
use tileink_runtime::{
    editor::{Components, Kind, Loaded},
    physics::{Motor, PhysicsBody},
    playback::Playback,
    studio::Studio,
};

fn body(
    s: &mut Studio,
    mode: &str,
    shape: &str,
    pos: Vec3,
    size: [f32; 3],
) -> anyhow::Result<usize> {
    s.create(Kind::Cube, None)?;
    let i = s.selected;
    s.scene.set_pose(i, Transform::from_translation(pos));
    let key = PhysicsBody::type_path();
    s.add_component(key)?;
    let mut v = s.scene.components(i).remove(key).unwrap();
    v["mode"] = json!(mode);
    v["shape"] = json!(shape);
    (v["width"], v["height"], v["depth"]) = (json!(size[0]), json!(size[1]), json!(size[2]));
    v["radius"] = json!(0.5);
    s.write_component(key, Some(v))?;
    Ok(i)
}
fn floor() -> anyhow::Result<Studio> {
    let mut s = Studio::blank(Components::editor());
    body(&mut s, "Static", "Box", Vec3::NEG_Y * 0.5, [30., 1., 30.])?;
    Ok(s)
}
#[test]
fn body_roundtrip_invalid_dimensions_and_play_isolation() -> anyhow::Result<()> {
    let mut s = floor()?;
    let i = body(&mut s, "Dynamic", "Sphere", Vec3::Y * 3., [1.; 3])?;
    let key = PhysicsBody::type_path();
    let mut bad = s.scene.components(i).remove(key).unwrap();
    bad["radius"] = json!(0.);
    assert!(s.write_component(key, Some(bad)).is_err());
    let d = tempfile::tempdir()?;
    let file = d.path().join("drop.tkscene");
    s.save_scene(&file)?;
    let reopened = Loaded::open(file)?.activate();
    assert_eq!(reopened.scene.snapshot(), s.scene.snapshot());
    let mut p = Playback::default();
    let mut ball = None;
    assert!(
        p.play_with(&reopened, |app| {
            let mut q = app.world_mut().query::<(Entity, &PhysicsBody)>();
            ball = q
                .iter(app.world())
                .find(|(_, b)| b.mode == tileink_runtime::physics::BodyMode::Dynamic)
                .map(|(e, _)| e);
        }) && p.pause()
    );
    assert!(!p.advance(std::time::Duration::from_millis(100)));
    for _ in 0..120 {
        assert!(p.step());
    }
    let h = p
        .world()
        .unwrap()
        .get::<Transform>(ball.unwrap())
        .unwrap()
        .translation
        .y;
    assert!((h - 0.5).abs() < 0.025, "settled at {h}");
    assert!(p.stop());
    assert_eq!(reopened.scene.pose(i).translation.y, 3.);
    Ok(())
}
#[test]
fn motor_slides_along_wall_jumps_once_and_lands() -> anyhow::Result<()> {
    let mut s = floor()?;
    body(
        &mut s,
        "Static",
        "Box",
        Vec3::new(2., 2., 0.),
        [1., 4., 20.],
    )?;
    body(
        &mut s,
        "Character",
        "Capsule",
        Vec3::new(0., 1.1, 0.),
        [1., 2., 1.],
    )?;
    let mut app = s.game_app();
    use bevy_time::TimeUpdateStrategy;
    app.insert_resource(TimeUpdateStrategy::FixedTimesteps(1));
    let mut q = app.world_mut().query::<(&Transform, &mut Motor)>();
    for _ in 0..30 {
        app.update();
    }
    let (_, mut motor) = q.single_mut(app.world_mut())?;
    assert!(motor.grounded);
    motor.direction = Vec2::ONE;
    for _ in 0..50 {
        app.update();
    }
    let (t, mut motor) = q.single_mut(app.world_mut())?;
    assert!(
        (0.94..1.05).contains(&t.translation.x) && t.translation.z > 1.5,
        "{:?}",
        t.translation
    );
    motor.direction = Vec2::ZERO;
    motor.jump = true;
    app.update();
    let (_, mut motor) = q.single_mut(app.world_mut())?;
    assert!(!motor.grounded && !motor.jump);
    motor.jump = true;
    for _ in 0..14 {
        app.update();
    }
    let (t, motor) = q.single(app.world())?;
    assert!(t.translation.y > 1.3 && !motor.jump);
    for _ in 0..110 {
        app.update();
    }
    let (t, motor) = q.single(app.world())?;
    assert!(motor.grounded && (t.translation.y - 1.).abs() < 0.04);
    Ok(())
}
#[test]
fn steep_ramp_blocks_uphill_motion_and_removing_body_disables_collision() -> anyhow::Result<()> {
    use tileink_runtime::{
        avian3d::prelude::{Collider, RigidBody},
        physics::{BodyMode, Shape},
    };
    let mut app = floor()?.game_app();
    let mut ramp = PhysicsBody {
        width: 8.,
        height: 0.2,
        depth: 10.,
        ..Default::default()
    };
    let slope = std::f32::consts::FRAC_PI_4;
    let wall = app
        .world_mut()
        .spawn((
            Transform::from_xyz(3., 1., 0.).with_rotation(glam::Quat::from_rotation_z(slope)),
            ramp.clone(),
        ))
        .id();
    ramp.mode = BodyMode::Character;
    ramp.shape = Shape::Capsule;
    ramp.height = 2.;
    ramp.slope_degrees = 25.;
    let hero = app
        .world_mut()
        .spawn((Transform::from_xyz(0., 1.05, 0.), ramp))
        .id();
    app.insert_resource(bevy_time::TimeUpdateStrategy::FixedTimesteps(1));
    for _ in 0..15 {
        app.update();
    }
    app.world_mut().get_mut::<Motor>(hero).unwrap().direction = Vec2::X;
    for _ in 0..45 {
        app.update();
    }
    let pos = app.world().get::<Transform>(hero).unwrap().translation;
    assert!(pos.y < 1.15 && pos.x < 2., "walked up steep ramp {pos}");
    app.world_mut().entity_mut(wall).remove::<PhysicsBody>();
    for _ in 0..33 {
        app.update();
    }
    assert!(
        app.world().get::<Collider>(wall).is_none() && app.world().get::<RigidBody>(wall).is_none()
    );
    assert!(app.world().get::<Transform>(hero).unwrap().translation.x > 3.);
    Ok(())
}
#[test]
fn replacing_a_live_character_between_steps_keeps_the_motor() -> anyhow::Result<()> {
    use tileink_runtime::physics::BodyMode;
    let mut app = floor()?.game_app();
    app.insert_resource(bevy_time::TimeUpdateStrategy::FixedTimesteps(1));
    let body = PhysicsBody {
        mode: BodyMode::Character,
        ..Default::default()
    };
    let id = app
        .world_mut()
        .spawn((Transform::from_xyz(0., 0.51, 0.), body.clone()))
        .id();
    for _ in 0..4 {
        app.update();
    }
    app.world_mut().get_mut::<Motor>(id).unwrap().direction = Vec2::X;
    app.world_mut()
        .entity_mut(id)
        .remove::<PhysicsBody>()
        .insert(body);
    app.update();
    assert_eq!(app.world().get::<Motor>(id).unwrap().direction, Vec2::X);
    app.update();
    assert!(app.world().get::<Transform>(id).unwrap().translation.x > 0.);
    Ok(())
}
