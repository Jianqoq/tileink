use bevy_ecs::prelude::*;
use bevy_tileink::ui::{Flow, UiClick, UiFrame, UiNode};
use glam::{Vec2, Vec3};
use std::time::Duration;
use tileink::{Canvas, scene3d::View};
use tileink_runtime::{
    bevy_input::{ButtonState, mouse::MouseButton},
    editor::{Components, Kind, Loaded, ui},
    input::Input,
    playback::Playback,
    studio::Studio,
};

#[test]
fn releasing_over_a_reassigned_button_does_not_activate_its_new_action() -> anyhow::Result<()> {
    let mut app = button()?.game_app();
    app.update();
    let w = app.world_mut();
    let id = w.query_filtered::<Entity, With<UiNode>>().single(w)?;
    let mut ui = w.resource_mut::<UiFrame>();
    ui.paint(
        &mut Canvas::new(500, 300, 1.),
        Vec2::new(500., 300.),
        View::default(),
    );
    ui.hover(Some(Vec2::splat(0.5)));
    ui.button(true);
    w.resource_mut::<tileink_runtime::input::GamePointer>().0 = Some(Vec2::splat(0.5));
    w.get_mut::<UiNode>(id).unwrap().action = "delete".into();
    app.update();
    let mut ui = app.world_mut().resource_mut::<UiFrame>();
    ui.hover(Some(Vec2::splat(0.5)));
    assert!(ui.button(false).is_none());
    Ok(())
}

fn button() -> anyhow::Result<Studio> {
    let mut s = Studio::blank(Components::editor());
    s.create(Kind::Ui, None)?;
    s.scene.update();
    Ok(s)
}
#[test]
fn edit_resize_cancel_history_and_validation() -> anyhow::Result<()> {
    let mut s = button()?;
    let size = Vec2::new(500., 300.);
    let initial = s.scene.snapshot();
    let (index, drag) = s.pick_ui(size * 0.5, size, false).unwrap();
    assert_eq!(index, s.selected);
    drag.preview(&mut s, Vec2::X * 25.);
    drag.preview(&mut s, Vec2::X * 95.);
    drag.finish(&mut s, false);
    let moved = s.scene.snapshot();
    assert_ne!(moved, initial);
    let (_, resize) = s.pick_ui(size * 0.5 + Vec2::X * 95., size, true).unwrap();
    resize.preview(&mut s, Vec2::splat(123.));
    resize.finish(&mut s, true);
    assert_eq!(s.scene.snapshot(), moved);
    assert!(s.undo());
    assert_eq!(s.scene.snapshot(), initial);
    assert!(s.redo());
    let mut value = s.scene.components(index).remove(ui::path()).unwrap();
    value["pixels_per_unit"] = 0.into();
    assert!(s.write_component(ui::path(), Some(value)).is_err());
    assert_eq!(s.scene.snapshot(), moved);
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("hud.tkscene");
    s.save_scene(&path)?;
    let reopened = Loaded::open(path)?.activate();
    assert_eq!(reopened.scene.snapshot(), moved);
    Ok(())
}

#[derive(Resource, Default)]
struct Clicks(Vec<String>);
#[test]
fn button_capture_only_releases_on_the_same_control_and_blur_cancels() -> anyhow::Result<()> {
    let mut p = Playback::default();
    p.play_with(&button()?, |a| {
        a.init_resource::<Clicks>().add_systems(
            bevy_app::Update,
            |mut clicks: ResMut<Clicks>, mut events: MessageReader<UiClick>| {
                clicks.0.extend(events.read().map(|e| e.action.clone()));
            },
        );
    });
    p.overlay(&mut Canvas::new(600, 400, 1.), [600, 400]);
    let step = Duration::from_millis(17);
    let at = |x| Input::Motion {
        position: Vec2::new(x, 0.5),
        delta: Vec2::ZERO,
    };
    let down = || Input::Button(MouseButton::Left, ButtonState::Pressed);
    let up = || Input::Button(MouseButton::Left, ButtonState::Released);
    // Two positions can arrive between renders, including across a boundary.
    p.input(at(0.95));
    p.input(down());
    p.input(at(0.5));
    p.input(up());
    p.advance(step);
    assert!(p.world().unwrap().resource::<Clicks>().0.is_empty());
    p.input(at(0.5));
    p.input(down());
    p.advance(step);
    assert!(p.world().unwrap().resource::<UiFrame>().consumes_pointer());
    p.input(at(0.95));
    p.input(up());
    p.advance(step);
    p.input(at(0.5));
    p.input(down());
    p.advance(step);
    p.input(Input::Blur);
    p.input(Input::Focus);
    p.input(at(0.5));
    p.advance(step);
    assert!(p.world().unwrap().resource::<Clicks>().0.is_empty());
    p.input(down());
    p.input(up());
    p.advance(step);
    assert_eq!(p.world().unwrap().resource::<Clicks>().0, ["activate"]);
    Ok(())
}

#[test]
fn column_children_clip_and_world_labels_follow_the_projection() -> anyhow::Result<()> {
    let mut s = button()?;
    let mut app = s.game_app();
    let world = app.world_mut();
    let parent = world
        .spawn(UiNode {
            size: [200., 90.],
            children: Flow::Column,
            padding: 10.,
            gap: 8.,
            ..UiNode::label("")
        })
        .id();
    let first = world
        .spawn((
            UiNode {
                size: [0., 40.],
                stretch: [1., 0.],
                ..UiNode::label("First")
            },
            ChildOf(parent),
        ))
        .id();
    let second = world
        .spawn((
            UiNode {
                size: [100., 50.],
                order: 1,
                ..UiNode::label("Second")
            },
            ChildOf(parent),
        ))
        .id();
    let spatial = world
        .spawn((
            UiNode {
                world_space: true,
                ..UiNode::label("Beacon")
            },
            bevy_transform::components::Transform::from_xyz(0., 0., -2.),
        ))
        .id();
    app.update();
    let view = View {
        camera: glam::Mat4::IDENTITY,
        ..Default::default()
    };
    let size = Vec2::splat(800.);
    let layout = app.world().resource::<UiFrame>().layout(size, view);
    let place = |e| *layout.iter().find(|r| r.entity == e).unwrap();
    assert_eq!(place(first).extent, Vec2::new(180., 40.));
    assert_eq!(place(second).min.y - place(first).min.y, 48.);
    assert_eq!(place(second).clip_max.y, 445.);
    let mut t = app
        .world_mut()
        .get_mut::<bevy_transform::components::Transform>(spatial)
        .unwrap();
    t.translation = Vec3::Z;
    app.update();
    assert!(
        !app.world()
            .resource::<UiFrame>()
            .layout(size, view)
            .iter()
            .any(|p| p.entity == spatial)
    );
    app.world_mut()
        .get_mut::<bevy_transform::components::Transform>(spatial)
        .unwrap()
        .translation = -Vec3::Z * 4.;
    app.update();
    let smaller = app
        .world()
        .resource::<UiFrame>()
        .layout(size, view)
        .into_iter()
        .find(|p| p.entity == spatial)
        .unwrap();
    assert_eq!(smaller.scale, place(spatial).scale * 0.5);
    s.scene.toggle(s.selected);
    s.scene.update();
    assert!(s.scene.world().resource::<UiFrame>().is_empty());
    Ok(())
}

#[test]
fn inspector_actions_protect_builtins_and_work_without_game_code() -> anyhow::Result<()> {
    let mut catalog = Components::editor();
    catalog.register_ui_action("resume_game", "Resume game")?;
    for invalid in ["", "activate", "tileink.hide", "resume_game", " "] {
        assert!(catalog.register_ui_action(invalid, "Replacement").is_err());
    }
    assert_eq!(
        catalog.ui_actions().find(|(key, _)| *key == "resume_game"),
        Some(("resume_game", "Resume game"))
    );
    let mut s = Studio::blank(catalog);
    s.create(Kind::Ui, None)?;
    let parent = s.selected;
    s.create(Kind::Ui, Some(parent))?;
    s.scene.update();
    let mut app = s.game_app();
    app.update();
    let w = app.world_mut();
    let (child, owner) = w
        .query::<(Entity, &ChildOf)>()
        .iter(w)
        .find_map(|(e, p)| w.get::<UiNode>(e).map(|_| (e, p.parent())))
        .unwrap();
    for (action, target, visible) in [
        ("resume_game", owner, true),
        ("tileink.toggle_children", child, false),
        ("tileink.toggle_children", child, true),
        ("tileink.hide", owner, false),
    ] {
        app.world_mut().write_message(UiClick {
            entity: owner,
            action: action.into(),
        });
        app.update();
        assert_eq!(app.world().get::<UiNode>(target).unwrap().visible, visible);
    }
    assert!(
        s.scene
            .world()
            .get::<UiNode>(s.scene.entity(parent))
            .unwrap()
            .visible
    );
    Ok(())
}
