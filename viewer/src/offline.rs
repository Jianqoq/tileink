//! Keep OpenEXR output in scene-linear units. PNG uses the same exposure,
//! filmic curve and sRGB transfer as the interactive lighting shader.
use anyhow::{Result, ensure};
use std::path::Path;
fn channel(value: f32, exposure: f32) -> u8 {
    let x = (value * exposure).clamp(0., 64.);
    let c = ((x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14)).clamp(0., 1.);
    let srgb = if c <= 0.0031308 {
        12.92 * c
    } else {
        1.055 * c.powf(1. / 2.4) - 0.055
    };
    (srgb * 255.).round() as u8
}
pub fn save(path: &Path, [w, h]: [u32; 2], pixels: &[[f32; 4]], exposure: f32) -> Result<()> {
    ensure!(
        w > 0
            && h > 0
            && pixels.len() == (w as usize) * (h as usize)
            && pixels.iter().flatten().all(|c| c.is_finite()),
        "invalid path tracer output"
    );
    let format = image::ImageFormat::from_path(path)?;
    match format {
        image::ImageFormat::OpenExr => image::save_buffer(
            path,
            bytemuck::cast_slice(pixels),
            w,
            h,
            image::ColorType::Rgba32F,
        )?,
        image::ImageFormat::Png => {
            let rgb = pixels
                .iter()
                .map(|p| [p[0], p[1], p[2]].map(|c| channel(c, exposure)))
                .collect::<Vec<_>>();
            image::save_buffer(
                path,
                bytemuck::cast_slice(&rgb),
                w,
                h,
                image::ColorType::Rgb8,
            )?;
        }
        _ => anyhow::bail!("choose .png or .exr"),
    }
    Ok(())
}
#[test]
fn exr_preserves_hdr_and_png_applies_exposure() -> Result<()> {
    let mut file = std::env::temp_dir().join(format!("tileink-path-{}.exr", std::process::id()));
    let hdr = [[3., 0.5, 0., 1.]];
    save(&file, [1, 1], &hdr, 0.5)?;
    let read = image::open(&file)?.to_rgba32f();
    std::fs::remove_file(&file)?;
    assert_eq!(read.get_pixel(0, 0).0, hdr[0]);
    file.set_extension("png");
    save(&file, [1, 1], &hdr, 0.5)?;
    let read = image::open(&file)?.to_rgb8();
    std::fs::remove_file(&file)?;
    assert_eq!(read.get_pixel(0, 0).0, [241, 165, 0]);
    assert!(save(&file, [2, 1], &hdr, 1.).is_err());
    Ok(())
}
