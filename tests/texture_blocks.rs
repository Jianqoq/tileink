#![cfg(tileink_native_runtime)]
#[path = "support/graphics.rs"]
mod graphics;
use tileink::scene3d::pbr::*;

#[test]
fn footprints_cover_partial_blocks_and_both_transfer_functions() {
    for n in 131..=184 {
        let format = BlockFormat::from_ktx(n).unwrap();
        let [w, h] = format.footprint();
        assert_eq!(format.level_bytes([1, 1]), Some(format.bytes()));
        assert_eq!(format.level_bytes([w + 1, h + 1]), Some(4 * format.bytes()));
    }
    assert_eq!(BlockFormat::from_ktx(158), Some(BlockFormat::Astc4x4));
    assert_eq!(BlockFormat::from_ktx(185), None);
    assert_eq!(BlockFormat::Bc3.level_bytes([u32::MAX; 2]), None);
}

#[test]
fn compressed_pages_upload_all_supported_formats_and_reject_bad_mips()
-> Result<(), Box<dyn std::error::Error>> {
    let ctx = graphics::context()?;
    for n in 131..=184 {
        let format = BlockFormat::from_ktx(n).unwrap();
        if n != format as u32 {
            continue;
        }
        let size = [19, 9];
        let bad = [vec![0; format.level_bytes(size).unwrap()], vec![0]];
        assert!(
            Atlas::upload_images(
                &ctx,
                &[AtlasImage::Blocks {
                    size,
                    format,
                    levels: &bad
                }]
            )
            .is_err()
        );
        if !format.supported(&ctx) {
            continue;
        }
        let levels = [bad[0].clone(), vec![0; format.level_bytes([9, 4]).unwrap()]];
        let (atlas, upload) = Atlas::upload_images(
            &ctx,
            &[AtlasImage::Blocks {
                size,
                format,
                levels: &levels,
            }],
        )?;
        assert_eq!(atlas.compressed_pages(), 1);
        drop(atlas);
        upload.wait()?;
    }
    ctx.check_validation()?;
    Ok(())
}
