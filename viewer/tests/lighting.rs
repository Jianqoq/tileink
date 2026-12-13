//! Verify that both file formats retain high-range radiance on the path
//! used by Studio, including replacement, a non-even extent and a live view.
use std::{error::Error, rc::Rc};
use tileink_runtime::{asset, studio::Studio};
#[path = "../../tests/support/graphics.rs"]
mod graphics;

#[test]
fn environment_replacement_preserves_the_scene_and_hdr_response() -> Result<(), Box<dyn Error>> {
    let ctx = graphics::context()?;
    let mut studio = Studio::default();
    let render = |studio: &mut Studio| -> Result<_, Box<dyn Error>> {
        let output = studio.render(&ctx, [321, 257])?;
        studio.finish_frame()?;
        Ok(output.readback()?.readback()?.pixels)
    };
    let reference = render(&mut studio)?;
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target");
    let temp = tempfile::tempdir_in(&root)?;
    let file = |ext: &str| temp.path().join(format!("lighting.{ext}"));
    let hdr = file("hdr");
    let exr = file("exr");
    let mut bytes = b"#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y 2 +X 4\n".to_vec();
    // RGBE exponent 131 gives linear red 4, beyond the LDR clamp.
    bytes.extend([128u8, 16, 8, 131].repeat(8));
    std::fs::write(&hdr, &bytes)?;
    let panorama = image::Rgb32FImage::from_pixel(4, 2, image::Rgb([4., 0.5, 0.25]));
    panorama.save(&exr)?;
    let radiance = asset::environment(&hdr)?;
    let open_exr = asset::environment(&exr)?;

    let before = studio.model.name.clone();
    studio.edit(None, |s| s.set_environment(Some((hdr, radiance))));
    let project = file("tkscene");
    studio.save_scene(&project)?;
    let doc: serde_json::Value = serde_json::from_slice(&std::fs::read(&project)?)?;
    assert_eq!(doc["scene"]["panorama"], "lighting.hdr");
    let lit = render(&mut studio)?;
    assert_ne!(lit, reference);
    let mut reopened = tileink_runtime::editor::Loaded::open(&project)?.activate();
    assert_eq!(render(&mut reopened)?, lit);
    studio.environment_map = Some(Rc::new(open_exr));
    assert_eq!(render(&mut studio)?, lit);
    studio.settings.cascades = true;
    let cascaded = render(&mut studio)?;
    assert_ne!(lit, cascaded);
    studio.settings.fill = 2.;
    let filled = render(&mut studio)?;
    assert_ne!(filled, cascaded);
    assert_eq!(before, studio.model.name);
    if std::env::var_os("TILEINK_SAVE_LIGHTING").is_some() {
        let backend = if cfg!(feature = "dx12") {
            "dx12"
        } else if cfg!(feature = "vulkan") {
            "vulkan"
        } else {
            "metal"
        };
        for (name, pixels) in [
            ("studio", reference),
            ("hdr", lit),
            ("cascades", cascaded),
            ("fill", filled),
        ] {
            image::save_buffer(
                root.join(format!("lighting-{backend}-{name}.png")),
                bytemuck::cast_slice(&pixels),
                321,
                257,
                image::ColorType::Rgba8,
            )?;
        }
    }
    ctx.check_validation()?;
    Ok(())
}
