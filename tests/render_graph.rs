#![cfg(tileink_native_runtime)]
use peniko::{
    Color,
    kurbo::{Affine, Rect},
};
use std::{error::Error, rc::Rc};
#[path = "support/graphics.rs"]
mod graphics;
use graphics::context;
use tileink::*;

#[test]
fn sampled_gpu_timing_reaches_existing_resources_and_excludes_other_contexts()
-> Result<(), Box<dyn Error>> {
    let mut ctx = context()?;
    if !ctx.capabilities().gpu_timestamps {
        assert!(ctx.gpu_timing_control().is_err());
        return Ok(());
    }
    let present = ctx.clone();
    let clock = ctx.gpu_timing_control()?;
    let scene = ctx.create_texture(8, 8)?;
    let ui = present.create_texture(8, 8)?;
    let upload = |texture: &NativeTexture| texture.upload_rgba8(vec![255; 8 * 8 * 4]);
    let idle = upload(&scene)?;
    clock.set_enabled(true);
    let timed = upload(&scene)?;
    let separate = upload(&ui)?;
    ctx.set_gpu_timing(false)?;
    let detached = upload(&ctx.create_texture(8, 8)?)?;
    let still_timed = upload(&scene)?;
    clock.set_enabled(false);
    assert!(idle.wait_with_gpu_time()?.is_none());
    assert!(timed.wait_with_gpu_time()?.is_some());
    assert!(separate.wait_with_gpu_time()?.is_none());
    assert!(detached.wait_with_gpu_time()?.is_none());
    assert!(still_timed.wait_with_gpu_time()?.is_some());
    assert!(upload(&scene)?.wait_with_gpu_time()?.is_none());
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn retained_graph_output_cannot_reenter_as_an_independent_input() -> Result<(), Box<dyn Error>> {
    use GraphResource::{Imported, Persistent};
    let ctx = context()?;
    let mut graph = RenderGraph::new(
        &ctx,
        &[Persistent, Imported, Imported],
        vec![
            GraphPass {
                stage: GraphStage::Canvas,
                reads: vec![],
                output: 0,
            },
            GraphPass {
                stage: GraphStage::Copy,
                reads: vec![1],
                output: 2,
            },
        ],
    )?;
    let mut renderer = NativeRenderer::with_context(&ctx, 8, 8)?;
    let canvas = Canvas::new(8, 8, 1.);
    let source = ctx.create_texture(8, 8)?;
    let target = ctx.create_texture(8, 8)?;
    renderer.render_to_texture(&canvas, &source)?.wait()?;
    let mut retained = None;
    for receipt in graph.execute([8, 8], &[&source, &target], |pass| {
        retained = Some(pass.output.clone());
        renderer.render_to_texture(&canvas, pass.output)
    })? {
        receipt.wait()?;
    }
    let alias = retained.ok_or("missing persistent output")?;
    assert!(
        graph
            .execute([8, 8], &[&alias, &target], |_| panic!(
                "must reject before submitting"
            ))
            .is_err()
    );
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn retry_pending_translation_without_scrolling_then_resume_reuse() -> Result<(), Box<dyn Error>> {
    let ctx = context()?;
    let root = RetainedNodeId::for_owner(1);
    let node = RetainedNodeId::for_owner(2);
    let mut scene = RetainedScene::new(128, 64, 1., root)?;
    let mut chart = Canvas::new(128, 64, 1.);
    chart.push_rect(Rect::new(8., 0., 65., 32.), Radius::ZERO, Color::WHITE);
    scene
        .transaction()
        .insert_scene(
            RetainedParent::content(root),
            None,
            node,
            Rc::new(chart),
            Affine::IDENTITY,
        )
        .commit()?;
    let mut renderer = NativeRenderer::with_context(&ctx, 128, 64)?;
    renderer.set_scroll_reuse(true);
    renderer.render_retained(&scene)?.wait()?;
    let invalid = ctx.create_texture(1, 1)?;
    for (x, reuse) in [(4., false), (8., true)] {
        scene
            .transaction()
            .set_transform(node, Affine::translate((x, 0.)))
            .commit()?;
        if !reuse {
            assert!(
                renderer
                    .render_retained_to_texture(&scene, &invalid)
                    .is_err()
            );
        }
        let actual = renderer.render_retained_to_image(&scene)?.readback()?;
        let expected = NativeRenderer::with_context(&ctx, 128, 64)?
            .render_retained_to_image(&scene)?
            .readback()?;
        assert_eq!(
            renderer.incremental_render_stats().scroll_reuse.is_some(),
            reuse
        );
        assert_eq!(actual.pixels, expected.pixels);
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn source_over_rounds_each_premultiplied_byte_for_all_alpha_pairs() -> Result<(), Box<dyn Error>> {
    let ctx = context()?;
    let base = ctx.create_texture(256, 256)?;
    let overlay = ctx.create_texture(256, 256)?;
    let output = ctx.create_texture(256, 256)?;
    let mut back = Vec::new();
    let mut front = Vec::new();
    for a in 0..=255 {
        for b in 0..=255 {
            back.extend([0, b, b, b]);
            front.extend([a, 0, 0, a]);
        }
    }
    base.upload_rgba8(back)?.wait()?;
    overlay.upload_rgba8(front)?.wait()?;
    let mut graph = RenderGraph::new(
        &ctx,
        &[GraphResource::Imported; 3],
        vec![GraphPass {
            stage: GraphStage::Composite,
            reads: vec![0, 1],
            output: 2,
        }],
    )?;
    for receipt in graph.execute([256; 2], &[&base, &overlay, &output], |_| unreachable!())? {
        receipt.wait()?;
    }
    let image = output.readback()?.readback()?;
    for (i, &p) in image.pixels.iter().enumerate() {
        let (a, b) = (i / 256, i % 256);
        let residual = (b * (255 - a) + 127) / 255;
        assert_eq!(
            p.to_le_bytes(),
            [
                a as u8,
                residual as u8,
                residual as u8,
                (a + residual) as u8
            ],
            "source alpha {a}, destination alpha {b}"
        );
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn a_rejected_view_cannot_evict_an_unchanged_retained_scene() -> Result<(), Box<dyn Error>> {
    let ctx = context()?;
    let target = ctx.create_texture(32, 32)?;
    let saved = RetainedScene::new(32, 32, 1., RetainedNodeId::for_owner(1))?;
    let other = RetainedScene::new(32, 32, 1., RetainedNodeId::for_owner(2))?;
    let mut renderer = NativeRenderer::with_context(&ctx, 32, 32)?;
    let route = NativeRenderTarget::persistent(&target, ExternalTextureHistoryId::new(1));
    renderer.render_retained_to_target(&saved, route)?.wait()?;
    for rejected in [&saved, &other] {
        assert!(
            renderer
                .render_retained_to_target(rejected, route.with_origin(1, 0))
                .is_err()
        );
        renderer.render_retained_to_target(&saved, route)?.wait()?;
        let stats = renderer.incremental_render_stats();
        assert_eq!(stats.dirty_tiles, 0);
        assert!(stats.materialized_scene_reused);
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn dynamic_background_preserves_alpha_and_idle_ui_across_target_changes()
-> Result<(), Box<dyn Error>> {
    use GraphResource::{Imported, Persistent, Temporary};
    let mut ctx = context()?;
    let timing = ctx.capabilities().gpu_timestamps;
    ctx.set_gpu_timing(timing)?;
    let mut graph = RenderGraph::new(
        &ctx,
        &[Imported, Persistent, Temporary, Imported],
        vec![
            GraphPass {
                stage: GraphStage::Canvas,
                reads: vec![],
                output: 1,
            },
            GraphPass {
                stage: GraphStage::Composite,
                reads: vec![0, 1],
                output: 2,
            },
            GraphPass {
                stage: GraphStage::Copy,
                reads: vec![2],
                output: 3,
            },
        ],
    )?;
    let mut ui = NativeRenderer::with_context(&ctx, 32, 16)?;
    let mut background = NativeRenderer::with_context(&ctx, 32, 16)?;
    for size in [[32, 16], [71, 37]] {
        let [w, h] = size;
        let root = RetainedNodeId::for_owner(1);
        let mut scene = RetainedScene::new(w, h, 1., root)?;
        let mut canvas = Canvas::new(w, h, 1.);
        canvas.push_rect(
            Rect::new(0., 0., 12., 12.),
            Radius::ZERO,
            Color::from_rgba8(255, 0, 0, 128),
        );
        scene
            .transaction()
            .insert_scene(
                RetainedParent::content(root),
                None,
                RetainedNodeId::for_owner(2),
                Rc::new(canvas),
                Affine::IDENTITY,
            )
            .commit()?;
        let base = ctx.create_texture(w, h)?;
        let output = ctx.create_texture(w, h)?;
        assert!(
            graph
                .execute(size, &[&base, &output], |_| unreachable!())
                .is_err()
        );
        let mut first = true;
        for (color, expected) in [
            (Color::from_rgb8(0, 0, 255), [0, 0, 255, 255]),
            (Color::from_rgb8(0, 255, 0), [0, 255, 0, 255]),
        ] {
            let dst = ctx.create_texture(w, h)?;
            background.set_clear_color(color);
            let write = background.render_to_texture(&Canvas::new(w, h, 1.), &base)?;
            assert!(
                graph
                    .execute(size, &[&base, &base], |_| unreachable!())
                    .is_err()
            );
            assert!(
                graph
                    .execute(size, &[&base, &dst], |_| Err(NativeError::Recording(
                        "aborted".into()
                    )))
                    .is_err()
            );
            let receipts = graph.execute(size, &[&base, &dst], |pass| {
                ui.render_retained_to_texture(&scene, pass.output)
            })?;
            if !first {
                let stats = ui.incremental_render_stats();
                assert_eq!((stats.dirty_tiles, stats.gpu_uploaded_bytes), (0, 0));
            }
            first = false;
            write.wait()?;
            for receipt in receipts {
                let elapsed = receipt.wait_with_gpu_time()?;
                assert_eq!(elapsed.is_some(), timing);
                if let Some(t) = elapsed {
                    assert!(t.as_secs_f64() < 30.);
                }
            }
            let pixels = dst.readback()?.readback()?.pixels;
            assert_eq!(pixels[20].to_le_bytes(), expected);
            let [r, g, b, a] = pixels[4].to_le_bytes();
            assert!(
                r.abs_diff(128) <= 1
                    && a == 255
                    && g.abs_diff(expected[1] / 2) <= 1
                    && b.abs_diff(expected[2] / 2) <= 1
            );
        }
    }
    ctx.check_validation()?;
    Ok(())
}
