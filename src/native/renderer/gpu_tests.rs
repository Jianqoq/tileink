use super::*;

mod clip_geometry;
mod command_storage;
mod command_topology;
mod early_occlusion;
mod fragment_membership;
mod fragment_resize;
mod frame_tools;
mod hierarchy_fragments;
mod incremental;
mod insertion_order;
mod layer_updates;
mod nested_changes;
mod offscreen_clips;
mod plan_fragments;
mod retained_damage;
mod root_insertions;
mod root_order;
mod selection_paint;

fn context() -> Result<NativeContext, Box<dyn std::error::Error>> {
    #[cfg(feature = "dx12")]
    let backend = crate::NativeBackend::Dx12;
    #[cfg(feature = "vulkan")]
    let backend = crate::NativeBackend::Vulkan;
    #[cfg(feature = "metal")]
    let backend = crate::NativeBackend::Metal;
    Ok(NativeContext::new(
        backend,
        &crate::NativeContextOptions {
            physical_adapter: Some(std::env::var("TILEINK_NATIVE_GPU")?),
            validation: false,
        },
    )?)
}

#[test]
#[ignore = "requires explicitly pinned physical GPU; run with --ignored"]
fn retained_resource_brush_survives_transform_then_sdf_arena_growth()
-> Result<(), Box<dyn std::error::Error>> {
    use crate::{Brush, FillRule, Image, ImageKey, PatternBrush, PatternSampling};
    use crate::{Radius, RetainedNodeId, RetainedParent, RetainedScene};
    use peniko::{
        Color, Extend,
        kurbo::{Affine, Rect, Shape},
    };
    let context = context()?;
    let key = ImageKey::new(1);
    let image = Image::from_rgba8(2, 2, [10, 20, 30, 255].repeat(4));
    let mut image_canvas = Canvas::new(64, 64, 1.0);
    image_canvas.push_rect(
        Rect::new(0.0, 0.0, 20.0, 20.0),
        Radius::ZERO,
        Brush::Pattern(PatternBrush::new_resource(
            crate::shared::image_resource::ImageResourceId::renderer(key),
            [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            Extend::Pad,
            PatternSampling::Nearest,
            255,
        )),
    );
    let geometry = |sdf| {
        let mut canvas = Canvas::new(64, 64, 1.0);
        for index in 0..16 {
            let x = 32.0 + f64::from(index % 4) * 8.0;
            let y = f64::from(index / 4) * 8.0;
            let rect = Rect::new(x, y, x + 6.0, y + 6.0);
            if sdf {
                canvas.push_rect(rect, Radius::ZERO, Color::WHITE);
            } else {
                canvas.push_path(
                    rect.to_path(0.1),
                    Color::WHITE,
                    Affine::IDENTITY,
                    FillRule::NonZero,
                    0.1,
                );
            }
        }
        Rc::new(canvas)
    };
    let paths = geometry(false);
    let sdfs = geometry(true);
    assert_eq!(paths.brush_blob.len(), sdfs.brush_blob.len());
    assert!(paths.sdf_blob.is_empty());
    assert!(sdfs.sdf_blob.len() > 256);
    let root = RetainedNodeId::for_owner(1);
    let image_node = RetainedNodeId::for_owner(2);
    let geometry_node = RetainedNodeId::for_owner(3);
    let mut scene = RetainedScene::new(64, 64, 1.0, root)?;
    scene
        .transaction()
        .insert_scene(
            RetainedParent::content(root),
            None,
            image_node,
            Rc::new(image_canvas),
            Affine::IDENTITY,
        )
        .insert_scene(
            RetainedParent::content(root),
            None,
            geometry_node,
            paths,
            Affine::IDENTITY,
        )
        .commit()?;
    let mut renderer = NativeRenderer::with_context(&context, 64, 64)?;
    renderer.insert_image(key, image.clone());
    for frame in 0..3 {
        if frame == 1 {
            scene
                .transaction()
                .set_transform(image_node, Affine::translate((1.0, 0.0)))
                .commit()?;
        } else if frame == 2 {
            // Keep brush storage unchanged while growing another node's SDF storage.
            scene
                .transaction()
                .replace_scene(geometry_node, std::rc::Rc::clone(&sdfs))
                .invalidate_all()
                .commit()?;
        }
        let actual = renderer.render_retained_to_image(&scene)?.readback()?;
        let mut fresh = NativeRenderer::with_context(&context, 64, 64)?;
        fresh.insert_image(key, image.clone());
        let expected = fresh.render_retained_to_image(&scene)?.readback()?;
        assert_eq!(
            expected.pixels[5 * 64 + 5],
            u32::from_le_bytes([10, 20, 30, 255])
        );
        assert!(
            actual.pixels == expected.pixels,
            "resource brush differs after frame {frame}"
        );
    }
    Ok(())
}

#[test]
#[ignore = "requires explicitly pinned physical GPU; run with --ignored"]
fn owned_resize_reuses_capacity_and_crops_readback_and_external_copy()
-> Result<(), Box<dyn std::error::Error>> {
    let context = context()?;
    let mut renderer = NativeRenderer::with_context(&context, 64, 48)?;
    let root = crate::RetainedNodeId::for_owner(1);
    let mut scene = crate::RetainedScene::new(64, 48, 1.0, root)?;
    let mut canvas = Canvas::new(96, 72, 1.0);
    canvas.push_rect(
        peniko::kurbo::Rect::new(2.5, 3.5, 92.5, 69.5),
        crate::Radius::ZERO,
        peniko::Color::from_rgba8(201, 31, 77, 197),
    );
    scene
        .transaction()
        .insert_scene(
            crate::RetainedParent::content(root),
            None,
            crate::RetainedNodeId::for_owner(2),
            Rc::new(canvas),
            peniko::kurbo::Affine::IDENTITY,
        )
        .commit()?;
    let mut previous: Option<crate::NativeTexture> = None;
    for (phase, (width, height)) in [(64, 48), (60, 44), (64, 48), (96, 72), (90, 68), (12, 10)]
        .into_iter()
        .enumerate()
    {
        scene.transaction().resize(width, height, 1.0).commit()?;
        renderer.render_retained(&scene)?.wait()?;
        let allocation = renderer.target.as_ref().unwrap();
        if let Some(previous) = &previous {
            assert_eq!(
                Rc::ptr_eq(&previous.state, &allocation.state),
                matches!(phase, 1 | 2 | 4),
                "nearby resize must reuse capacity; growth and large shrink must replace it"
            );
        }
        previous = Some(allocation.clone());
        let image = renderer.render_retained_to_image(&scene)?.readback()?;
        assert_eq!((image.width, image.height), (width, height));
        let mut fresh = NativeRenderer::with_context(&context, width, height)?;
        assert_eq!(
            image.pixels,
            fresh.render_retained_to_image(&scene)?.readback()?.pixels
        );
        let external = context.create_texture(width + 3, height + 4)?;
        renderer
            .render_retained_to_target(
                &scene,
                crate::NativeRenderTarget::transient(&external).with_origin(2, 3),
            )?
            .wait()?;
        let output = external.readback()?.readback()?;
        for y in 0..height + 4 {
            for x in 0..width + 3 {
                let expected = if x >= 2 && x < width + 2 && y >= 3 && y < height + 3 {
                    image.pixels[((y - 3) * width + x - 2) as usize]
                } else {
                    0
                };
                assert_eq!(output.pixels[(y * (width + 3) + x) as usize], expected);
            }
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires explicitly pinned physical GPU; run with --ignored"]
fn completed_unchanged_owned_frames_need_no_submission() -> Result<(), Box<dyn std::error::Error>> {
    let context = context()?;
    let mut renderer = NativeRenderer::with_context(&context, 16, 16)?;
    let scene = crate::RetainedScene::new(16, 16, 1.0, crate::RetainedNodeId::for_owner(1))?;
    let first = renderer.render_retained(&scene)?;
    // Without an observed completion, a no-damage receipt must still wait for
    // the earlier queued writes. GPU speed alone cannot justify skipping this.
    let second = renderer.render_retained(&scene)?;
    assert_eq!(renderer.incremental_render_stats().queue_submissions, 1);
    second.wait()?;
    first.wait()?;
    let idle = renderer.render_retained(&scene)?;
    assert_eq!(renderer.incremental_render_stats().queue_submissions, 0);
    assert!(idle.is_complete()?);
    idle.wait()?;
    // Readback and external output still have real work even with no damage.
    let image = renderer.render_retained_to_image(&scene)?.readback()?;
    assert_eq!(renderer.incremental_render_stats().queue_submissions, 1);
    assert!(image.pixels.iter().all(|pixel| *pixel == 0));
    let target = context.create_texture(16, 16)?;
    renderer
        .render_retained_to_texture(&scene, &target)?
        .wait()?;
    assert_eq!(renderer.incremental_render_stats().queue_submissions, 1);
    renderer.set_clear_color(peniko::Color::from_rgb8(200, 30, 60));
    renderer.render_retained(&scene)?.wait()?;
    assert_eq!(renderer.incremental_render_stats().queue_submissions, 1);
    Ok(())
}

#[test]
#[ignore = "requires explicitly pinned physical GPU; run with --ignored"]
fn retained_opacity_updates_match_fresh_render() -> Result<(), Box<dyn std::error::Error>> {
    use crate::{RetainedLayerDescriptor, RetainedNodeId, RetainedParent, RetainedScene};
    use peniko::kurbo::{Affine, Rect, Shape};
    let context = context()?;
    let mut renderer = NativeRenderer::with_context(&context, 16, 16)?;
    let root = RetainedNodeId::for_owner(1);
    let layer = RetainedNodeId::for_owner(2);
    let descriptor = |opacity| RetainedLayerDescriptor::Opacity {
        path: Rect::new(0.0, 0.0, 16.0, 16.0).to_path(0.1),
        transform: Affine::IDENTITY,
        tolerance: 0.1,
        opacity,
    };
    let mut canvas = Canvas::new(16, 16, 1.0);
    canvas.push_rect(
        Rect::new(0.0, 0.0, 8.0, 8.0),
        crate::Radius::ZERO,
        peniko::Color::from_rgb8(30, 130, 220),
    );
    let mut scene = RetainedScene::new(16, 16, 1.0, root)?;
    scene
        .transaction()
        .insert_layer(RetainedParent::content(root), None, layer, descriptor(0.75))
        .insert_scene(
            RetainedParent::content(layer),
            None,
            RetainedNodeId::for_owner(3),
            Rc::new(canvas),
            Affine::IDENTITY,
        )
        .commit()?;
    renderer.render_retained(&scene)?.wait()?;
    let original_plan = Rc::as_ptr(
        renderer
            .persistent_scene
            .as_ref()
            .unwrap()
            .canvas()
            .compiled_plan
            .as_ref()
            .unwrap(),
    );
    // Changing only the layer must invalidate its composited output, even when
    // the child geometry and its cached content remain unchanged.
    for opacity in [0.25, 0.75, 0.0, 1.0] {
        scene
            .transaction()
            .update_layer(layer, descriptor(opacity))
            .commit()?;
        let actual = renderer.render_retained_to_image(&scene)?.readback()?;
        let updated_plan = Rc::as_ptr(
            renderer
                .persistent_scene
                .as_ref()
                .unwrap()
                .canvas()
                .compiled_plan
                .as_ref()
                .unwrap(),
        );
        assert_eq!(
            updated_plan, original_plan,
            "opacity updates must patch the plan in place"
        );
        let mut fresh = NativeRenderer::with_context(&context, 16, 16)?;
        let expected = fresh.render_retained_to_image(&scene)?.readback()?;
        assert_eq!(actual.pixels, expected.pixels, "layer opacity {opacity}");
    }
    Ok(())
}

#[test]
#[ignore = "requires explicitly pinned physical GPU; run with --ignored"]
fn many_opacity_layers_do_not_exhaust_descriptor_heaps() -> Result<(), Box<dyn std::error::Error>> {
    use crate::{RetainedLayerDescriptor, RetainedNodeId, RetainedParent, RetainedScene};
    use peniko::kurbo::{Affine, Rect, Shape};
    let context = context()?;
    let mut renderer = NativeRenderer::with_context(&context, 16, 16)?;
    let root = RetainedNodeId::for_owner(1);
    let mut scene = RetainedScene::new(16, 16, 1.0, root)?;
    let mut canvas = Canvas::new(16, 16, 1.0);
    canvas.push_rect(
        Rect::new(0.0, 0.0, 8.0, 8.0),
        crate::Radius::ZERO,
        peniko::Color::WHITE,
    );
    let canvas = Rc::new(canvas);
    let mut transaction = scene.transaction();
    // More passes than a shader-visible sampler heap can hold must not impose
    // an artificial scene-size limit. Every layer still has real GPU work.
    for index in 0..5000 {
        let layer = RetainedNodeId::for_owner(2 + index * 2);
        transaction
            .insert_layer(
                RetainedParent::content(root),
                None,
                layer,
                RetainedLayerDescriptor::Opacity {
                    path: Rect::new(0.0, 0.0, 16.0, 16.0).to_path(0.1),
                    transform: Affine::IDENTITY,
                    tolerance: 0.1,
                    opacity: 0.75,
                },
            )
            .insert_scene(
                RetainedParent::content(layer),
                None,
                RetainedNodeId::for_owner(3 + index * 2),
                std::rc::Rc::clone(&canvas),
                Affine::IDENTITY,
            );
    }
    transaction.commit()?;
    let mut config = renderer.incremental_render_config();
    config.mode = crate::IncrementalRenderMode::ForceFull;
    renderer.set_incremental_render_config(config);
    // The second frame skips already initialized cached surfaces. Page selection
    // must use actual pass indices, not the count of executed dispatches.
    for frame in 0..2 {
        if frame == 1 {
            let mut transaction = scene.transaction();
            for index in (0..5000).step_by(2) {
                transaction.set_transform(
                    RetainedNodeId::for_owner(3 + index * 2),
                    Affine::translate((0.5, 0.5)),
                );
            }
            transaction.commit()?;
        }
        let image = renderer.render_retained_to_image(&scene)?.readback()?;
        assert_eq!(image.pixels[0], u32::MAX);
        assert_eq!(image.pixels[15], 0);
    }
    Ok(())
}

#[test]
#[ignore = "requires explicitly pinned physical GPU; run with --ignored"]
fn raster_invalidation_preserves_pixels_across_content_updates()
-> Result<(), Box<dyn std::error::Error>> {
    use crate::{RetainedNodeId, RetainedParent, RetainedScene};
    use peniko::kurbo::{Affine, Rect};
    let context = context()?;
    let root = RetainedNodeId::for_owner(1);
    let child = RetainedNodeId::for_owner(2);
    let mut scene = RetainedScene::new(32, 32, 1.0, root)?;
    let mut canvas = Canvas::new(32, 32, 1.0);
    canvas.push_rect(
        Rect::new(2.0, 2.0, 10.0, 10.0),
        crate::Radius::ZERO,
        peniko::Color::WHITE,
    );
    scene
        .transaction()
        .insert_scene(
            RetainedParent::content(root),
            None,
            child,
            Rc::new(canvas),
            Affine::IDENTITY,
        )
        .commit()?;
    let mut renderer = NativeRenderer::with_context(&context, 32, 32)?;
    for frame in 0..6 {
        // Include invalidation before the first upload, ordinary raster-only
        // frames, a skipped content commit, and a following raster-only frame.
        if frame == 3 {
            scene
                .transaction()
                .set_transform(child, Affine::translate((8.0, 0.0)))
                .commit()?;
        }
        let mut transaction = scene.transaction();
        if frame % 2 == 0 {
            transaction.invalidate_all();
        } else {
            transaction.invalidate_rect(Rect::new(0.0, 0.0, 4.0, 4.0));
        }
        transaction.commit()?;
        let actual = renderer.render_retained_to_image(&scene)?.readback()?;
        let mut fresh = NativeRenderer::with_context(&context, 32, 32)?;
        let expected = fresh.render_retained_to_image(&scene)?.readback()?;
        assert_eq!(actual.pixels, expected.pixels, "frame {frame}");
    }
    Ok(())
}

#[test]
#[cfg(any(feature = "dx12", feature = "vulkan"))]
#[ignore = "requires explicitly pinned physical GPU; run with --ignored"]
fn dense_clip_slots_survive_reuse_mutation_and_plain_frame()
-> Result<(), Box<dyn std::error::Error>> {
    use peniko::kurbo::Rect;
    let context = context()?;
    let mut renderer = NativeRenderer::with_context(&context, 64, 64)?;
    for (frame, (clip_width, color)) in [
        (Some(48.0), peniko::Color::from_rgb8(220, 30, 40)),
        (Some(48.0), peniko::Color::from_rgb8(220, 30, 40)),
        (Some(32.0), peniko::Color::from_rgb8(30, 40, 220)),
        (None, peniko::Color::from_rgb8(30, 220, 40)),
        (Some(48.0), peniko::Color::from_rgb8(220, 30, 40)),
    ]
    .into_iter()
    .enumerate()
    {
        let mut canvas = Canvas::new(64, 64, 1.0);
        if let Some(width) = clip_width {
            canvas.push_clip_sdf_rect_layer(Rect::new(0.0, 0.0, width, 64.0), crate::Radius::ZERO);
        }
        canvas.push_rect(Rect::new(0.0, 0.0, 64.0, 64.0), crate::Radius::ZERO, color);
        if clip_width.is_some() {
            canvas.pop_layer();
        }
        let actual = renderer.render_to_image(&canvas)?.readback()?;
        let mut fresh = NativeRenderer::with_context(&context, 64, 64)?;
        let expected = fresh.render_to_image(&canvas)?.readback()?;
        assert_eq!(actual.pixels, expected.pixels, "frame {frame}");
    }
    Ok(())
}

#[test]
#[ignore = "requires explicitly pinned physical GPU; run with --ignored"]
fn newly_inserted_clipped_page_matches_fresh_render() -> Result<(), Box<dyn std::error::Error>> {
    use crate::{
        RetainedLayerDescriptor, RetainedNodeId, RetainedParent, RetainedScene, Sdf, SdfRect,
    };
    use peniko::kurbo::{Affine, Point, Rect};
    let context = context()?;
    let root = RetainedNodeId::for_owner(1);
    let mut scene = RetainedScene::new(128, 128, 1.0, root)?;
    let leaf = |color| {
        let mut canvas = Canvas::new(128, 128, 1.0);
        canvas.push_rect(
            Rect::new(0.0, 0.0, 128.0, 128.0),
            crate::Radius::ZERO,
            color,
        );
        Rc::new(canvas)
    };
    scene
        .transaction()
        .insert_scene(
            RetainedParent::content(root),
            None,
            RetainedNodeId::for_owner(2),
            leaf(peniko::Color::BLACK),
            Affine::IDENTITY,
        )
        .commit()?;
    let mut renderer = NativeRenderer::with_context(&context, 128, 128)?;
    renderer.render_retained_to_image(&scene)?.readback()?;
    for index in 0..4 {
        let layer = RetainedNodeId::for_owner(10 + index * 2);
        let mut tx = scene.transaction();
        if index > 0 {
            tx.remove_subtree(RetainedNodeId::for_owner(10 + (index - 1) * 2));
        }
        tx.insert_layer(
            RetainedParent::content(root),
            None,
            layer,
            RetainedLayerDescriptor::ClipSdf {
                sdf: Sdf::Rect(SdfRect {
                    start: Point::new(10.0, 10.0),
                    end: Point::new(100.0, 100.0),
                    radius: crate::Radius::ZERO,
                }),
                transform: Affine::IDENTITY,
            },
        )
        .insert_scene(
            RetainedParent::content(layer),
            None,
            RetainedNodeId::for_owner(11 + index * 2),
            leaf(peniko::Color::WHITE),
            Affine::IDENTITY,
        )
        .commit()?;
        let actual = renderer.render_retained_to_image(&scene)?.readback()?;
        let mut fresh = NativeRenderer::with_context(&context, 128, 128)?;
        let expected = fresh.render_retained_to_image(&scene)?.readback()?;
        assert!(
            actual.pixels == expected.pixels,
            "page {index} differs from a fresh render"
        );
    }
    Ok(())
}

mod opacity_groups;
