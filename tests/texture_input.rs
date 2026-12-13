#![cfg(tileink_native_runtime)]
#[path = "../examples/common/texture_producer.rs"]
mod producer;
use peniko::{
    Extend,
    kurbo::{Affine, Rect},
};
use std::{error::Error, rc::Rc};
#[path = "support/graphics.rs"]
mod graphics;
use graphics::context;
use tileink::*;
const KEY: ImageKey = ImageKey::new(5);
const W: u32 = 256;
const H: u32 = 128;
type TestResult = Result<(), Box<dyn Error>>;

#[test]
fn static_asset_upload_respects_row_pitch_and_publishes_only_complete_writes() -> TestResult {
    let ctx = context()?;
    let asset = ctx.create_texture(3, 2)?;
    let pixels = [
        [13, 27, 59, 255],
        [128, 0, 0, 128],
        [0; 4],
        [0, 0, 255, 255],
        [255; 4],
        [0, 255, 0, 255],
    ];
    let upload = asset.upload_rgba8(pixels.concat())?;
    let snapshot = asset.readback()?;
    for invalid in [0, 23, 25] {
        assert!(asset.upload_rgba8(vec![0; invalid]).is_err());
    }
    let expected = pixels.map(u32::from_le_bytes);
    assert_eq!(snapshot.readback()?.pixels, expected);
    upload.wait()?;
    assert_eq!(asset.readback()?.readback()?.pixels, expected);

    let mut renderer = NativeRenderer::with_context(&ctx, W, H)?;
    renderer.bind_texture(KEY, &asset, TextureContent::Tracked)?;
    let canvas = viewport(0.);
    let output = ctx.create_texture(W, H)?;
    renderer.render_to_texture(&canvas, &output)?.wait()?;
    let before = output.readback()?;
    let update = asset.clone().upload_rgba8(vec![255; 24])?;
    let draw = renderer.render_to_texture(&canvas, &output)?;
    assert_ne!(before.readback()?.pixels[32 * W as usize + 32], u32::MAX);
    assert_eq!(
        output.readback()?.readback()?.pixels[32 * W as usize + 32],
        u32::MAX
    );
    update.wait()?;
    draw.wait()?;
    ctx.check_validation()?;
    Ok(())
}

fn viewport(radius: f32) -> Canvas {
    let mut canvas = Canvas::new(W, H, 1.);
    let area = Rect::new(8., 8., 56., 56.);
    canvas.push_clip_sdf_rect_layer(area, Radius::all(radius));
    canvas.push_image_key(area, KEY, Extend::Pad, PatternSampling::Bilinear);
    canvas.pop_layer();
    canvas
}
fn equal(a: &Image, b: &Image) {
    assert_eq!((a.width, a.height), (b.width, b.height));
    assert_eq!(
        a.pixels
            .iter()
            .zip(&b.pixels)
            .enumerate()
            .find(|(_, (x, y))| x != y),
        None
    );
}
fn check_alpha(pixel: u32, red: bool) {
    let [r, g, b, a] = pixel.to_le_bytes();
    // Half coverage can quantize either way on an RGBA8 storage write.
    assert!(a.abs_diff(128) <= 1);
    assert_eq!([r, g, b], if red { [a, 0, 0] } else { [0, 0, a] });
}
#[test]
fn repeated_clipped_inputs_follow_queue_writes_and_retained_edits() -> TestResult {
    let ctx = context()?;
    let texture = ctx.create_texture(17, 9)?;
    let pipe = producer::pipeline(17, 9)?;
    let root = RetainedNodeId::for_owner(1);
    let a = RetainedNodeId::for_owner(2);
    let b = RetainedNodeId::for_owner(3);
    let mut scene = RetainedScene::new(W, H, 1., root)?;
    let mut blurred = Canvas::new(W, H, 1.);
    blurred.push_blur_group(2.);
    blurred.append(&viewport(8.), peniko::kurbo::Point::ZERO);
    blurred.pop_layer();
    let mut glass = Canvas::new(W, H, 1.);
    glass.push_backdrop_layer(
        Filter::Blur {
            std_dev_x: 3.,
            std_dev_y: 3.,
            sampling: BlurSampling::default(),
        },
        Region::rect(Rect::new(44., 12., 80., 44.), Radius::all(4.)),
    );
    glass.pop_layer();
    let parent = RetainedParent::content(root);
    scene
        .transaction()
        .insert_scene(parent, None, a, Rc::new(viewport(12.)), Affine::IDENTITY)
        .insert_scene(
            parent,
            None,
            b,
            Rc::new(blurred),
            Affine::translate((144., 32.)),
        )
        .insert_scene(
            parent,
            None,
            RetainedNodeId::for_owner(4),
            Rc::new(glass),
            Affine::IDENTITY,
        )
        .commit()?;
    let renderer = || NativeRenderer::with_context(&ctx, W, H);
    let mut auto = renderer()?;
    let mut full = renderer()?;
    full.set_incremental_render_config(IncrementalRenderConfig {
        mode: IncrementalRenderMode::ForceFull,
        ..Default::default()
    });
    for r in [&mut auto, &mut full] {
        r.bind_texture(KEY, &texture, TextureContent::Tracked)?;
    }
    for frame in 0..6 {
        let producer = producer::paint(&ctx, &pipe, &texture, frame)?;
        match frame {
            3 => {
                scene
                    .transaction()
                    .set_transform(b, Affine::translate((80., 56.)))
                    .commit()?;
            }
            4 => {
                scene.transaction().remove_subtree(b).commit()?;
            }
            5 => {
                assert!(auto.render_retained_to_texture(&scene, &texture).is_err());
            }
            _ => {}
        }
        let actual = auto.render_retained_to_image(&scene)?.readback()?;
        producer.wait()?;
        let stats = auto.incremental_render_stats();
        if (1..=2).contains(&frame) {
            assert!(
                !stats.full_redraw
                    && stats.dirty_tiles > 0
                    && stats.dirty_tiles < stats.total_tiles,
                "{stats:?}"
            );
            assert!(stats.materialized_scene_reused);
        }
        equal(&actual, &full.render_retained_to_image(&scene)?.readback()?);
        let mut fresh = renderer()?;
        fresh.bind_texture(KEY, &texture, TextureContent::Tracked)?;
        equal(
            &actual,
            &fresh.render_retained_to_image(&scene)?.readback()?,
        );
        check_alpha(actual.pixels[24 * W as usize + 18], frame % 2 == 1);
        if frame >= 3 {
            assert_eq!(actual.pixels[60 * W as usize + 184], 0);
        }
        auto.render_retained(&scene)?.wait()?;
        let idle = auto.incremental_render_stats();
        assert_eq!(
            (
                idle.gpu_uploaded_bytes,
                idle.dirty_tiles,
                idle.queue_submissions
            ),
            (0, 0, 0)
        );
    }
    assert!(auto.remove_image(KEY));
    assert!(
        auto.render_retained_to_image(&scene)?
            .readback()?
            .pixels
            .iter()
            .all(|p| *p == 0)
    );
    let replacement = ctx.create_texture(17, 9)?;
    let write = producer::paint(&ctx, &pipe, &replacement, 0)?;
    auto.bind_texture(KEY, &replacement, TextureContent::External(1))?;
    let pending = auto.render_retained_to_image(&scene)?;
    auto.bind_texture(KEY, &texture, TextureContent::External(1))?;
    drop(replacement);
    let next = auto.render_retained_to_image(&scene)?;
    check_alpha(pending.readback()?.pixels[24 * W as usize + 18], false);
    check_alpha(next.readback()?.pixels[24 * W as usize + 18], true);
    write.wait()?;
    for (version, dirty) in [
        (TextureContent::External(1), false),
        (TextureContent::External(2), true),
        (TextureContent::Volatile, true),
        (TextureContent::Volatile, true),
    ] {
        auto.bind_texture(KEY, &texture, version)?;
        auto.render_retained(&scene)?.wait()?;
        assert_eq!(auto.incremental_render_stats().dirty_tiles != 0, dirty);
    }
    Ok(())
}
#[test]
fn invalid_binding_is_atomic_and_feedback_is_rejected_before_recording() -> TestResult {
    let ctx = context()?;
    let mut renderer = NativeRenderer::with_context(&ctx, W, H)?;
    let texture = ctx.create_texture(W, H)?;
    let view = viewport(0.);
    renderer.bind_texture(KEY, &texture, TextureContent::Tracked)?;
    assert!(
        renderer
            .bind_texture(
                KEY,
                &context()?.create_texture(W, H)?,
                TextureContent::Tracked
            )
            .is_err()
    );
    assert!(renderer.render_to_texture(&view, &texture.clone()).is_err());
    assert!(renderer.clear_images());
    renderer.render_to_texture(&view, &texture)?.wait()?;
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn external_update_reaches_all_keys_on_the_same_allocation() -> TestResult {
    let ctx = context()?;
    let texture = ctx.create_texture(8, 8)?;
    let other = ImageKey::new(7);
    let mut renderer = NativeRenderer::with_context(&ctx, W, H)?;
    for key in [KEY, other] {
        renderer.bind_texture(key, &texture, TextureContent::External(1))?;
    }
    let mut canvas = viewport(3.);
    canvas.push_image_key(
        Rect::new(160., 8., 192., 40.),
        other,
        Extend::Pad,
        PatternSampling::Nearest,
    );
    let root = RetainedNodeId::for_owner(1);
    let mut scene = RetainedScene::new(W, H, 1., root)?;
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
    renderer.set_incremental_render_config(IncrementalRenderConfig {
        capture_active_tiles: true,
        ..IncrementalRenderConfig::default()
    });
    renderer.render_retained(&scene)?.wait()?;
    renderer.bind_texture(KEY, &texture, TextureContent::External(2))?;
    renderer.render_retained(&scene)?.wait()?;
    let stats = renderer.incremental_render_stats();
    assert!(!stats.full_redraw);
    assert!(stats.active_tiles.contains(&0));
    assert!(stats.active_tiles.contains(&10));
    ctx.check_validation()?;
    Ok(())
}
