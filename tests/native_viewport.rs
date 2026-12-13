#![cfg(tileink_native_runtime)]
use peniko::kurbo::Rect;
use std::{cell::Cell, error::Error, rc::Rc};
use tileink::*;
#[path = "support/graphics.rs"]
mod graphics;

#[test]
fn viewport_produces_once_per_recording_and_releases_removed_images() -> Result<(), Box<dyn Error>>
{
    let context = graphics::context()?;
    let mut renderer = NativeRenderer::with_context(&context, 16, 16)?;
    let calls = Rc::new(Cell::new(0));
    let output = context.create_texture(8, 8)?;
    let rect = Rect::new(4., 4., 12., 12.);
    for channel in [32, 240] {
        let mut canvas = Canvas::new(16, 16, 1.);
        let observed = Rc::clone(&calls);
        let tex = output.clone();
        canvas
            .push_viewport(rect, (8, 8), PatternSampling::Bilinear, move |_| {
                observed.set(observed.get() + 1);
                tex.upload_rgba8([channel, 0, 0, 255].repeat(64))?.wait()?;
                Ok(tex.clone())
            })
            .ok_or("missing draw")?;
        for _ in 0..2 {
            let image = renderer.render_to_image(&canvas)?.readback()?;
            assert_eq!(image.pixels[8 * 16 + 8].to_le_bytes(), [channel, 0, 0, 255]);
        }
    }
    assert_eq!(calls.get(), 2);
    renderer.render(&Canvas::new(16, 16, 1.))?.wait()?;
    assert_eq!(Rc::strong_count(&calls), 1);
    context.check_validation()?;
    Ok(())
}

#[test]
fn cached_viewport_cannot_alias_copy_destination() -> Result<(), Box<dyn Error>> {
    let ctx = graphics::context()?;
    let mut renderer = NativeRenderer::with_context(&ctx, 8, 8)?;
    let tex = ctx.create_texture(12, 12)?;
    tex.upload_rgba8(vec![255; 12 * 12 * 4])?.wait()?;
    let mut canvas = Canvas::new(8, 8, 1.);
    let input = tex.clone();
    canvas.push_viewport(
        Rect::new(0., 0., 8., 8.),
        (12, 12),
        PatternSampling::Bilinear,
        move |_| Ok(input.clone()),
    );
    renderer.render(&canvas)?.wait()?;
    for target in [
        NativeRenderTarget::transient(&tex),
        NativeRenderTarget::persistent(&tex, ExternalTextureHistoryId::new(1)).with_origin(2, 2),
    ] {
        assert!(renderer.render_to_target(&canvas, target).is_err());
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn viewport_write_updates_distant_tracked_draw_in_same_frame() -> Result<(), Box<dyn Error>> {
    let ctx = graphics::context()?;
    let mut renderer = NativeRenderer::with_context(&ctx, 512, 128)?;
    let tex = ctx.create_texture(8, 8)?;
    tex.upload_rgba8(vec![255; 256])?.wait()?;
    let key = ImageKey::new(6);
    renderer.bind_texture(key, &tex, TextureContent::Tracked)?;
    let root = RetainedNodeId::for_owner(1);
    let leaf = RetainedNodeId::for_owner(2);
    let tracked = RetainedNodeId::for_owner(3);
    let mut scene = RetainedScene::new(512, 128, 1., root)?;
    let mut stable = Canvas::new(512, 128, 1.);
    stable.push_image_key(
        Rect::new(8., 8., 56., 56.),
        key,
        peniko::Extend::Pad,
        PatternSampling::Bilinear,
    );
    scene
        .transaction()
        .insert_scene(
            RetainedParent::content(root),
            None,
            tracked,
            Rc::new(stable),
            peniko::kurbo::Affine::IDENTITY,
        )
        .insert_scene(
            RetainedParent::content(root),
            None,
            leaf,
            Rc::new(Canvas::new(512, 128, 1.)),
            peniko::kurbo::Affine::IDENTITY,
        )
        .commit()?;
    for red in [31, 149, 205] {
        let mut canvas = Canvas::new(512, 128, 1.);
        let input = tex.clone();
        canvas.push_viewport(
            Rect::new(448., 8., 496., 56.),
            (8, 8),
            PatternSampling::Bilinear,
            move |_| {
                input.upload_rgba8([red, 0, 0, 255].repeat(64))?.wait()?;
                Ok(input.clone())
            },
        );
        scene
            .transaction()
            .replace_scene(leaf, Rc::new(canvas))
            .commit()?;
        let snapshot = renderer.render_retained_to_image(&scene)?.readback()?;
        assert_eq!(
            snapshot.pixels[32 * 512 + 32].to_le_bytes(),
            [red, 0, 0, 255]
        );
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn viewport_rejects_invalid_extents_aliases_and_undefined_pixels() -> Result<(), Box<dyn Error>> {
    let ctx = graphics::context()?;
    let mut renderer = NativeRenderer::with_context(&ctx, 8, 8)?;
    let tex = ctx.create_texture(8, 8)?;
    let mut canvas = Canvas::new(8, 8, 1.);
    let rect = Rect::new(0., 0., 8., 8.);
    assert!(
        canvas
            .push_viewport(rect, (0, 8), PatternSampling::Bilinear, |_| unreachable!())
            .is_none()
    );
    let input = tex.clone();
    canvas.push_viewport(rect, (8, 8), PatternSampling::Bilinear, move |_| {
        Ok(input.clone())
    });
    assert!(renderer.render(&canvas).is_err());
    tex.upload_rgba8(vec![255; 256])?.wait()?;
    assert!(renderer.render_to_texture(&canvas, &tex).is_err());
    renderer.render(&canvas)?.wait()?;
    let mut bad = Canvas::new(8, 8, 1.);
    bad.push_viewport(rect, (4, 4), PatternSampling::Bilinear, move |_| {
        Ok(tex.clone())
    });
    assert!(renderer.render(&bad).is_err());
    ctx.check_validation()?;
    Ok(())
}
