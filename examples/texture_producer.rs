//! Submit several frames to the same texture without CPU pixel transfers.
#[cfg(tileink_native_runtime)]
#[path = "common/device.rs"]
mod device;
#[cfg(tileink_native_runtime)]
#[path = "common/texture_producer.rs"]
mod producer;

#[cfg(not(tileink_native_runtime))]
fn main() -> Result<(), &'static str> {
    Err("GPU texture exchange requires a native backend")
}

#[cfg(tileink_native_runtime)]
fn main() -> device::DemoResult {
    use peniko::{Extend, kurbo::Rect};
    use tileink::{Canvas, ImageKey, NativeRenderer, PatternSampling, Radius, TextureContent};
    let context = device::context()?;
    let texture = context.create_texture(257, 129)?;
    let pipe = producer::pipeline(257, 129)?;
    let mut renderer = NativeRenderer::with_context(&context, 576, 176)?;
    let key = ImageKey::new(1);
    renderer.bind_texture(key, &texture, TextureContent::Tracked)?;
    let mut canvas = Canvas::new(576, 176, 1.);
    for x in [20., 299.] {
        let rect = Rect::new(x, 23., x + 257., 152.);
        canvas.push_clip_sdf_rect_layer(rect, Radius::all(24.));
        canvas.push_image_key(rect, key, Extend::Pad, PatternSampling::Bilinear);
        canvas.pop_layer();
    }
    let output = context.create_texture(576, 176)?;
    let mut receipts = Vec::new();
    for i in 0..4 {
        receipts.push(producer::paint(&context, &pipe, &texture, i)?);
        receipts.push(renderer.render_to_texture(&canvas, &output)?);
    }
    // The queue retains the allocation independently of these host handles.
    drop(texture);
    drop(renderer);
    for receipt in receipts {
        receipt.wait()?;
    }
    context.check_validation()?;
    output
        .readback()?
        .readback()?
        .save("target/texture-producer.png")?;
    Ok(())
}
