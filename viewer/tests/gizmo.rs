use glam::{Mat4, Quat, Vec2, Vec3};
use tileink_runtime::{
    editor::gizmo::{Gizmo, Tool},
    studio::Studio,
};
#[test]
fn constraints_match_the_projected_local_axes_even_under_an_affine_parent() {
    let mut model = Studio::default().model;
    model.nodes[1].parent = Some(0);
    model.nodes[0].local = Mat4::from_scale_rotation_translation(
        Vec3::new(1.5, 0.7, 1.),
        Quat::from_rotation_y(0.3),
        Vec3::ZERO,
    );
    model.nodes[1].local = Mat4::from_rotation_z(0.2);
    let mut s = Studio::new(model);
    s.selected = 1;
    let size = Vec2::new(800., 500.);
    for tool in [Tool::Move, Tool::Rotate, Tool::Scale] {
        s.scene.update();
        let g = Gizmo::new(&s, tool, size).unwrap();
        assert!(g.begin(g.center).is_none());
        let (a, b) = if tool == Tool::Rotate {
            (g.curves[2][9], g.curves[2][29])
        } else {
            (g.curves[2][0].lerp(g.curves[2][1], 0.65), g.curves[2][1])
        };
        let op = g.begin(a).unwrap();
        assert_eq!(op.axis, 2);
        let old = s.scene.pose(1);
        op.preview(&mut s, b - a);
        op.finish(&mut s, true);
        assert_eq!(s.scene.pose(1), old);
        assert!(!s.dirty());
        op.preview(&mut s, (b - a) * 0.4);
        op.preview(&mut s, b - a);
        op.finish(&mut s, false);
        let next = s.scene.pose(1);
        match tool {
            Tool::Move => assert!(next.translation.z > 0. && next.translation.x.abs() < 1e-5),
            Tool::Rotate => {
                assert!((next.rotation * Vec3::X).abs_diff_eq(old.rotation * Vec3::Y, 1e-4))
            }
            Tool::Scale => assert!(next.scale.z > 1. && next.scale.x == 1.),
            _ => unreachable!(),
        }
        assert!(s.undo() && !s.undo());
        assert_eq!(s.scene.pose(1), old);
    }
    s.scene.toggle(0);
    assert!(Gizmo::new(&s, Tool::Move, size).is_none());
}
#[test]
fn old_drag_cannot_write_a_matching_id_in_another_world() {
    let s = Studio::default();
    let g = Gizmo::new(&s, Tool::Move, Vec2::splat(600.)).unwrap();
    let op = g.begin(g.curves[0][0].lerp(g.curves[0][1], 0.7)).unwrap();
    let mut other = Studio::default();
    let mut pose = other.scene.pose(other.selected);
    pose.translation.x = 42.;
    other.scene.set_pose(other.selected, pose);
    op.preview(&mut other, Vec2::new(8., 0.));
    op.finish(&mut other, false);
    assert_eq!(other.scene.pose(other.selected), pose);
    assert!(!other.dirty());
}
#[test]
fn empty_view_and_navigation_do_not_intercept_drags() {
    let s = Studio::default();
    assert!(Gizmo::new(&s, Tool::Orbit, Vec2::splat(600.)).is_none());
    assert!(Gizmo::new(&s, Tool::Move, Vec2::ZERO).is_none());
    let g = Gizmo::new(&s, Tool::Move, Vec2::splat(600.)).unwrap();
    assert!(g.begin(Vec2::ZERO).is_none());
}
#[test]
fn changing_selection_cannot_strand_a_preview_outside_history() {
    let mut s = Studio::default();
    let original = s.selected;
    let g = Gizmo::new(&s, Tool::Move, Vec2::splat(600.)).unwrap();
    let op = g.begin(g.curves[0][0].lerp(g.curves[0][1], 0.7)).unwrap();
    let before = s.scene.pose(original);
    op.preview(&mut s, Vec2::new(12., 0.));
    assert_ne!(s.scene.pose(original), before);
    s.selected = (original + 1) % s.scene.len();
    op.finish(&mut s, false);
    assert!(s.undo());
    assert_eq!(s.scene.pose(original), before);
}
