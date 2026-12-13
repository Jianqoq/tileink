use super::*;
use crate::{
    CandleStick, IncrementalRenderConfig, IncrementalRenderMode, Radius, RetainedNodeId,
    RetainedParent, RetainedScene, SdfLine, SdfLineCap,
};
use peniko::{
    Color,
    kurbo::{Affine, Circle, Point, Rect},
};

fn chart(batched: bool) -> Canvas {
    let mut canvas = Canvas::new(205, 123, 1.25);
    let rects: Vec<_> = (-4..30)
        .map(|i| {
            let x = f64::from(i) * 9.25;
            Rect::new(x, -8., x + 5.25, 165.)
        })
        .collect();
    let dots = [
        Circle::new((60.25, 82.5), 37.5),
        Circle::new((121., 78.), 35.),
    ];
    let bars = [
        CandleStick::new(41., 4., 101., 38., 74., 7, 1),
        CandleStick::new(82., 8., 72., 16., 54., 7, 1),
    ];
    let points = [
        Point::new(-6., 105.),
        Point::new(80.25, 44.75),
        Point::new(230., 96.),
    ];
    let color = Color::from_rgba8(49, 97, 215, 165);
    if batched {
        let ids = canvas.push_rects(&rects, Radius::ZERO, color);
        canvas.set_draw_color(ids.get(8).unwrap(), Color::BLACK);
        canvas.push_circles(&dots, color);
        canvas.push_candlesticks(&bars, Color::WHITE);
        canvas.push_polyline(&points, 2., SdfLineCap::Round, color);
    } else {
        for (i, r) in rects.into_iter().enumerate() {
            canvas.push_rect(r, Radius::ZERO, if i == 8 { Color::BLACK } else { color });
        }
        for c in dots {
            canvas.push_circle(c, color);
        }
        for c in bars {
            canvas.push_candlestick(c, Color::WHITE);
        }
        for p in points.windows(2) {
            canvas.push_line(SdfLine::new(p[0], p[1], 2., SdfLineCap::Round), color);
        }
    }
    canvas
}

#[test]
#[ignore = "requires explicitly pinned physical GPU; run with --ignored"]
fn scroll_and_batch_match_scalar_full_redraw_and_capture_exact_work()
-> Result<(), Box<dyn std::error::Error>> {
    let context = context()?;
    let root = RetainedNodeId::for_owner(1);
    let node = RetainedNodeId::for_owner(2);
    let mut scene = RetainedScene::new(205, 123, 1.25, root)?;
    scene
        .transaction()
        .insert_scene(
            RetainedParent::content(root),
            None,
            node,
            Rc::new(chart(true)),
            Affine::IDENTITY,
        )
        .commit()?;
    let mut renderer = NativeRenderer::with_context(&context, 205, 123)?;
    let mut reference = NativeRenderer::with_context(&context, 205, 123)?;
    let baseline = reference.render_to_image(&chart(false))?.readback()?;
    let actual = renderer.render_retained_to_image(&scene)?.readback()?;
    assert!(
        baseline.pixels == actual.pixels,
        "batch differs from scalar"
    );
    assert!(renderer.frame_profiles().is_empty());
    renderer.set_incremental_render_config(IncrementalRenderConfig {
        capture_active_tiles: true,
        ..Default::default()
    });
    renderer.set_profile_capacity(2);
    renderer.set_scroll_reuse(true);
    reference.set_incremental_render_config(IncrementalRenderConfig {
        mode: IncrementalRenderMode::ForceFull,
        ..Default::default()
    });
    for (x, y, reuse) in [
        (4., 0., true),
        (-4., 8., true),
        (-4., -4., true),
        (0.5, 0., false),
        (0., 0., false),
        (8., -4., true),
        (240., 4., false),
        (0., 0., false),
    ] {
        scene
            .transaction()
            .set_transform(node, Affine::translate((x, y)))
            .commit()?;
        let actual = renderer.render_retained_to_image(&scene)?.readback()?;
        let expected = reference.render_retained_to_image(&scene)?.readback()?;
        let stats = renderer.incremental_render_stats();
        assert_eq!(actual.pixels.len(), expected.pixels.len());
        assert_eq!(stats.scroll_reuse.is_some(), reuse, "{x} {y} {stats:?}");
        assert_eq!(renderer.frame_profiles().back().unwrap().stats, stats);
        if reuse {
            assert!(stats.dirty_tiles < stats.changed_tiles);
            assert_eq!(stats.active_tiles.len(), stats.dirty_tiles as usize);
        }
        assert_eq!(
            actual
                .pixels
                .iter()
                .zip(&expected.pixels)
                .position(|(a, b)| a != b),
            None,
            "at {x} {y}"
        );
    }
    renderer.render_retained(&scene)?.wait()?;
    renderer.render_retained(&scene)?.wait()?;
    assert_eq!(renderer.frame_profiles().len(), 2);
    let last = renderer.frame_profiles().back().unwrap();
    assert_eq!(last.stats.queue_submissions, 0);
    assert!(last.encoding.is_zero() && last.submission.is_zero());
    Ok(())
}

#[test]
#[ignore = "requires explicitly pinned physical GPU; run with --ignored"]
fn scroll_rejects_fixed_content_invalid_history_and_failed_output()
-> Result<(), Box<dyn std::error::Error>> {
    let context = context()?;
    let root = RetainedNodeId::for_owner(1);
    let node = RetainedNodeId::for_owner(2);
    let sibling = RetainedNodeId::for_owner(3);
    let mut scene = RetainedScene::new(205, 123, 1.25, root)?;
    let parent = RetainedParent::content(root);
    scene
        .transaction()
        .insert_scene(parent, None, node, Rc::new(chart(true)), Affine::IDENTITY)
        .insert_scene(
            parent,
            None,
            sibling,
            Rc::new(chart(false)),
            Affine::IDENTITY,
        )
        .commit()?;
    let mut renderer = NativeRenderer::with_context(&context, 205, 123)?;
    renderer.set_profile_capacity(6);
    renderer.set_scroll_reuse(true);
    renderer.render_retained(&scene)?.wait()?;
    scene
        .transaction()
        .set_transform(node, Affine::translate((4., 0.)))
        .commit()?;
    renderer.render_retained(&scene)?.wait()?;
    assert!(renderer.incremental_render_stats().scroll_reuse.is_none());
    let advance = |scene: &mut RetainedScene, i: f64| {
        scene
            .transaction()
            .set_transform(node, Affine::translate((i + 4., 0.)))
            .set_transform(sibling, Affine::translate((i, 0.)))
            .commit()
    };
    advance(&mut scene, 4.)?;
    renderer.render_retained(&scene)?.wait()?;
    assert!(renderer.incremental_render_stats().scroll_reuse.is_some());
    advance(&mut scene, 8.)?;
    let invalid = context.create_texture(1, 1)?;
    assert!(
        renderer
            .render_retained_to_texture(&scene, &invalid)
            .is_err()
    );
    assert_eq!(
        renderer.frame_profiles().len(),
        3,
        "failed submissions have no profile"
    );
    advance(&mut scene, 12.)?;
    let actual = renderer.render_retained_to_image(&scene)?.readback()?;
    let expected = NativeRenderer::with_context(&context, 205, 123)?
        .render_retained_to_image(&scene)?
        .readback()?;
    assert!(
        actual.pixels == expected.pixels,
        "reused an unsubmitted placement"
    );
    assert!(renderer.incremental_render_stats().scroll_reuse.is_none());
    advance(&mut scene, 16.)?;
    renderer.invalidate_retained_history();
    renderer.render_retained(&scene)?.wait()?;
    assert!(renderer.incremental_render_stats().scroll_reuse.is_none());
    advance(&mut scene, 20.)?;
    scene
        .transaction()
        .replace_scene(node, Rc::new(chart(true)))
        .commit()?;
    renderer.render_retained(&scene)?.wait()?;
    assert!(renderer.incremental_render_stats().scroll_reuse.is_none());
    advance(&mut scene, 24.)?;
    renderer.set_incremental_render_config(IncrementalRenderConfig {
        mode: IncrementalRenderMode::ForceFull,
        ..Default::default()
    });
    renderer.render_retained(&scene)?.wait()?;
    assert!(renderer.incremental_render_stats().scroll_reuse.is_none());
    Ok(())
}

#[test]
#[ignore = "requires explicitly pinned physical GPU; run with --ignored"]
fn empty_strip_is_cleared_and_returning_to_the_full_scene_keeps_edits()
-> Result<(), Box<dyn std::error::Error>> {
    let context = context()?;
    let size = 256;
    let mut renderer = NativeRenderer::with_context(&context, size, size)?;
    let root = RetainedNodeId::for_owner(1);
    let node = RetainedNodeId::for_owner(2);
    let mut scene = RetainedScene::new(size, size, 1., root)?;
    let mut content = Canvas::new(size, size, 1.);
    let rects: Vec<_> = (0..size)
        .map(|i| Rect::new(0., f64::from(i), 256., f64::from(i + 1)))
        .collect();
    content.push_rects(&rects, Radius::ZERO, Color::WHITE);
    scene
        .transaction()
        .insert_scene(
            RetainedParent::content(root),
            None,
            node,
            Rc::new(content),
            Affine::IDENTITY,
        )
        .commit()?;
    renderer.set_clear_color(Color::BLACK);
    renderer.render_retained(&scene)?.wait()?;
    let full_upload = renderer.incremental_render_stats().gpu_uploaded_bytes;
    renderer.set_scroll_reuse(true);
    scene
        .transaction()
        .set_transform(node, Affine::translate((-32., 0.)))
        .commit()?;
    let scrolled = renderer.render_retained_to_image(&scene)?.readback()?;
    let stats = renderer.incremental_render_stats();
    assert!(stats.scroll_reuse.is_some());
    assert!(stats.gpu_uploaded_bytes < full_upload);
    assert_eq!(scrolled.pixels[223], u32::MAX);
    assert_eq!(scrolled.pixels[224], 0xff00_0000);
    renderer.set_scroll_reuse(false);
    scene
        .transaction()
        .set_transform(node, Affine::translate((-16., 0.)))
        .commit()?;
    let ordinary = renderer.render_retained_to_image(&scene)?.readback()?;
    assert!(renderer.incremental_render_stats().scroll_reuse.is_none());
    assert_eq!(ordinary.pixels[239], u32::MAX);
    assert_eq!(ordinary.pixels[240], 0xff00_0000);
    Ok(())
}
