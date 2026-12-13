use super::*;

#[test]
fn batches_match_scalar_geometry_and_keep_independent_paint() {
    let mut batch = Canvas::new(128, 64, 1.25);
    let mut scalar = Canvas::new(128, 64, 1.25);
    let rects = [Rect::new(0., 0., 8., 9.), Rect::new(5.5, 2., 15., 17.)];
    let circles = [Circle::new((18., 23.), 4.)];
    let candles = [SdfCandleStick::new(33., 1., 32., 4., 25., 5, 1)];
    let points = [Point::ZERO, Point::ZERO, Point::new(23., 17.)];
    let lines = [SdfLine::new(points[0], points[2], 2., SdfLineCap::Butt)];
    let white = Color::WHITE;
    for rect in rects {
        scalar.push_rect(rect, Radius::ZERO, white);
    }
    scalar.push_circle(circles[0], white);
    scalar.push_candlestick(candles[0], white);
    scalar.push_line(lines[0], white);
    scalar.push_line(lines[0], white);
    let ids = batch.push_rects(&rects, Radius::ZERO, white);
    assert_eq!(ids.len(), 2);
    assert_eq!(ids.get(2), None);
    assert_eq!(
        batch.draw_records[0].brush_offset,
        batch.draw_records[1].brush_offset
    );
    batch.push_circles(&circles, white);
    batch.push_candlesticks(&candles, white);
    batch.push_lines(&lines, white);
    let last = batch.push_polyline(&points, 2., SdfLineCap::Butt, white);
    assert_eq!(last.len(), 1);
    assert_eq!(last.get(0), batch.draw_id_at(5));
    assert_eq!(batch.sdf_blob, scalar.sdf_blob);
    assert_eq!(batch.draw_count(), scalar.draw_count());
    assert!(batch.brush_blob.len() < scalar.brush_blob.len());
    let first = ids.get(0).unwrap();
    assert!(batch.set_draw_color(first, Color::BLACK));
    assert_eq!(batch.draw_solid_color(first), Some(Color::BLACK));
    assert_eq!(batch.draw_solid_color(ids.get(1).unwrap()), Some(white));
    batch.reset();
    batch.push_rects(&rects, Radius::ZERO, white);
    assert!(!batch.set_draw_color(first, Color::BLACK));
}

#[test]
fn empty_segments_allocate_no_paint_and_caps_keep_point_coverage() {
    let mut canvas = Canvas::new(16, 16, 1.);
    let points = [Point::ZERO; 2];
    assert!(
        canvas
            .push_rects(&[], Radius::ZERO, Color::WHITE)
            .is_empty()
    );
    for width in [0., -1., f32::NAN, 1.] {
        assert!(
            canvas
                .push_polyline(&points, width, SdfLineCap::Butt, Color::WHITE)
                .is_empty()
        );
    }
    assert!(canvas.brush_blob.is_empty());
    assert_eq!(
        canvas
            .push_polyline(&points, 1., SdfLineCap::Round, Color::WHITE)
            .len(),
        1
    );
}
