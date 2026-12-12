use peniko::{
    Color,
    kurbo::{Affine, Rect, Shape, Stroke},
};
use tileink::{Canvas, FillRule, Filter, Mask, MaskKind, Radius, Region, ShadowOptions};

#[test]
fn layout_edges_survive_scaling_and_affine_append() {
    let mut child = Canvas::new(40, 40, 1.5);
    let rect = Rect::new(5.0, 7.25, 11.5, 18.0);
    child.push_rect(rect, Radius::all(2.0), Color::WHITE);
    assert_eq!(child.recorded_paint_bounds(), Some(rect));

    let mut scene = Canvas::new(220, 160, 1.5);
    scene.append_transformed(&child, Affine::new([2., 0., 0., -1., 165., 30.]));
    assert_eq!(
        scene.recorded_paint_bounds(),
        Some(Rect::new(175., 12., 188., 22.75))
    );

    let path = Rect::new(2.25, 5.5, 9.5, 11.25);
    child.reset();
    child.push_path(
        path.to_path(0.1),
        Color::WHITE,
        Affine::IDENTITY,
        FillRule::NonZero,
        0.1,
    );
    assert_eq!(child.recorded_paint_bounds(), Some(path));
}

#[test]
fn paint_effects_are_bounded_before_outer_clips() {
    let mut scene = Canvas::new(200, 160, 1.5);
    scene.push_clip_sdf_rect_layer(Rect::new(23.5, 10., 90., 100.), Radius::ZERO);
    scene.push_blur_group(3.);
    scene.push_rect(Rect::new(24., 25., 45., 40.), Radius::ZERO, Color::WHITE);
    scene.pop_layer();
    scene.pop_layer();
    assert_eq!(
        scene.recorded_paint_bounds(),
        Some(Rect::new(23.5, 16., 54., 49.))
    );

    scene.reset();
    scene.push_rect_stroke(
        Rect::new(24., 25., 45., 40.),
        Radius::ZERO,
        Stroke::new(4.),
        Color::WHITE,
    );
    assert_eq!(
        scene.recorded_paint_bounds(),
        Some(Rect::new(22., 23., 47., 42.))
    );

    scene.reset();
    scene.push_rect_shadow(
        Rect::new(24., 25., 45., 40.),
        Radius::ZERO,
        ShadowOptions::new(-7., 2., 1., 0.75),
        Color::BLACK,
    );
    assert_eq!(
        scene.recorded_paint_bounds(),
        Some(Rect::new(13., 23., 42., 46.))
    );
}

#[test]
fn invisible_paint_and_empty_intersections_do_not_claim_geometry() {
    let mut scene = Canvas::new(20, 20, 1.5);
    assert_eq!(scene.recorded_paint_bounds(), None);

    let rect = Rect::new(-7.5, 1., 25.5, 22.);
    let fill = scene.push_rect(rect, Radius::ZERO, Color::TRANSPARENT);
    scene.push_opacity_group(0.);
    scene.push_rect(rect, Radius::ZERO, Color::WHITE);
    scene.pop_layer();
    scene.push_clip_sdf_rect_layer(Rect::new(25.5, 1., 30., 22.), Radius::ZERO);
    scene.push_rect(rect, Radius::ZERO, Color::WHITE);
    scene.pop_layer();
    assert_eq!(scene.recorded_paint_bounds(), None);

    assert!(scene.set_draw_color(fill, Color::WHITE));
    assert_eq!(scene.recorded_paint_bounds(), Some(rect));
    scene.reset();
    assert_eq!(scene.recorded_paint_bounds(), None);
}

#[test]
fn masks_and_backdrop_filters_have_distinct_output_regions() {
    let mut scene = Canvas::new(220, 160, 1.5);
    let mut mask = Canvas::new(220, 160, 1.5);
    mask.push_rect(Rect::new(175., 20., 194., 60.), Radius::ZERO, Color::WHITE);
    scene.push_mask_layer(
        mask,
        Mask {
            region: Region::rect(Rect::new(170., 29.5, 190., 72.), Radius::ZERO),
            kind: MaskKind::Alpha,
        },
    );
    scene.push_rect(Rect::new(165., 10., 200., 40.), Radius::ZERO, Color::WHITE);
    scene.pop_layer();
    assert_eq!(
        scene.recorded_paint_bounds(),
        Some(Rect::new(175., 29.5, 190., 40.))
    );

    let region = Region::rect(Rect::new(160.5, 35., 164., 60.), Radius::ZERO);
    scene.push_backdrop_layer(Filter::Brightness(0.5), region.clone());
    scene.pop_layer();
    assert_eq!(
        scene.recorded_paint_bounds(),
        Some(Rect::new(160.5, 29.5, 190., 60.))
    );

    scene.reset();
    scene.push_filter_layer(
        Filter::Flood {
            brush: Color::WHITE.into(),
        },
        region,
    );
    scene.pop_layer();
    assert_eq!(
        scene.recorded_paint_bounds(),
        Some(Rect::new(160.5, 35., 164., 60.))
    );
}
