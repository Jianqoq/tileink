//! Reverse exchange. Reuse one retained Canvas instrument on every face.
#[cfg(tileink_native_runtime)]
#[path = "common/model.rs"]
mod model;

#[cfg(tileink_native_runtime)]
fn main() -> model::DemoResult {
    use tileink::{NativeRenderer, scene3d::Renderer3D};
    let ctx = model::context()?;
    let asset = model::cube(&ctx)?;
    let mut ui = NativeRenderer::with_context(&ctx, 384, 384)?;
    let panel = model::instrument()?;
    let albedo = ctx.create_texture(384, 384)?;
    let target = ctx.create_texture(640, 480)?;
    let mut viewport = Renderer3D::new(&ctx);
    for frame in 0..24 {
        let upload = ui.render_retained_to_texture(&panel, &albedo)?;
        let stats = ui.incremental_render_stats();
        if frame > 0 && (stats.gpu_uploaded_bytes != 0 || stats.dirty_tiles != 0) {
            return Err("stationary material was redrawn".into());
        }
        let instance = model::draw(&asset, &albedo, frame as f32 * 0.03);
        let draw = viewport
            .render(&target, [640, 480], model::camera(), &[instance])?
            .ok_or("empty viewport")?;
        upload.wait()?;
        draw.wait()?;
    }
    target
        .readback()?
        .readback()?
        .save("target/canvas-material.png")?;
    Ok(())
}
#[cfg(not(tileink_native_runtime))]
fn main() -> Result<(), &'static str> {
    Err("indexed viewport requires a native backend")
}
