use super::*;
use tileink::scene3d::{
    Msaa, Renderer3D, View,
    pbr::{self, ReferencePreview},
};

#[test]
fn reference_crop_uses_the_full_film_and_does_not_feed_back() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mut renderer = Renderer3D::new(&ctx);
    let view = View::default();
    let size = [61, 37];
    let target = ctx.create_texture(size[0], size[1])?;
    assert!(renderer.begin_ray_reference(view, [0; 2], size).is_err());
    renderer.set_ray_display(pbr::RayDisplay {
        tone_map: pbr::RayToneMap::Hable,
        auto_exposure: Some([-6., 6.]),
    })?;
    // A mipmapped base color also checks that pixel derivatives and mip selection
    // use the full film, not the narrower compute dispatch.
    let texels: Vec<u8> = (0..32 * 32)
        .flat_map(|i| [if ((i / 32) ^ i) & 4 != 0 { 255 } else { 8 }, 255, 96, 255])
        .collect();
    let (atlas, job) = pbr::Atlas::upload(&ctx, [([32, 32], texels.as_slice())])?;
    job.wait()?;
    let quad = vertices().map(|mut v| {
        v.uv = [0.5 + 0.125 * v.position[0], 0.5 + 0.125 * v.position[1]];
        v
    });
    let mesh = Mesh::new(&ctx, &quad, QUAD)?;
    let chain = LodChain::new(&mesh);
    let mut material = pbr::Material {
        color: [0.72, 0.12, 0.025, 1.0],
        workflow: pbr::Workflow::Unlit,
        ..Default::default()
    };
    material.maps[pbr::Slot::Base as usize] = Some(pbr::Map {
        image: 0,
        uv: 0,
        address: [tileink::scene3d::AddressMode::Repeat; 2],
        nearest: false,
        minification: pbr::Minification::LinearMipLinear,
        offset: [0.; 2],
        scale: [1.; 2],
        rotation: 0.,
    });
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &[material],
        instances: &[pbr::Instance {
            motion_id: 1,
            model: Mat4::from_scale(Vec3::splat(0.162)),
            material: 0,
            geometry: &chain,
        }],
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    let settings = pbr::RaySettings {
        environment: [0.009; 3],
        bounces: 2,
        ..Default::default()
    };
    scene
        .render_rays(&mut renderer, &target, size, view, settings, &[])?
        .wait()?;
    let before = d.read_f32(renderer.ray_output().unwrap())?;
    let live = target.readback()?.readback()?.pixels;
    assert!(
        renderer
            .begin_ray_reference(view, [60, 36], [2, 1])
            .is_err()
    );
    let mut crop = renderer.begin_ray_reference(view, [16, 7], [29, 25])?;
    let mut full = renderer.begin_ray_reference(view, [0; 2], size)?;
    assert!(
        crop.present(&renderer, ReferencePreview::Reference)
            .is_err()
    );
    crop.advance(&renderer)?;
    let one = crop.read_linear()?;
    let probe = crop.inspect_pixel(&renderer, [30, 18], 0.05)?;
    assert_eq!(probe.sample_count, 1);
    assert_eq!(probe.mean, probe.replay.radiance);
    assert_eq!(probe.mean, one[(18 - 7) * 29 + 30 - 16][..3]);
    assert_eq!(probe.beauty, before[18 * 61 + 30][..3]);
    assert_eq!(probe.replay.events.len(), 1);
    assert_eq!(probe.replay.events[0].bounce, 0);
    assert!(probe.rr.is_none() && probe.relative_noise.is_none());
    assert_eq!(probe.confidence, 0.);
    assert!(crop.inspect_pixel(&renderer, [45, 12], 0.05).is_err());
    assert!(crop.inspect_pixel(&renderer, [30, 18], 0.).is_err());
    assert!(crop.relative_error().is_err());
    for _ in 1..8 {
        crop.advance(&renderer)?;
    }
    assert!(full.advance_batch(&renderer, 9).is_err());
    assert_eq!(full.advance_batch(&renderer, 8)?, 8);
    let small = crop.read_linear()?;
    let large = full.read_linear()?;
    assert!(
        one.iter()
            .zip(&small)
            .any(|(a, b)| (a[0] - b[0]).abs() > 0.01)
    );
    assert!(crop.relative_error()?.is_finite());
    for (i, px) in small.iter().enumerate() {
        assert_eq!(px[3], 1.);
        assert_eq!(*px, large[(i / 29 + 7) * 61 + i % 29 + 16]);
    }
    let show =
        |image: &NativeTexture| -> Result<Vec<u32>> { Ok(image.readback()?.readback()?.pixels) };
    let reference = show(crop.present(&renderer, ReferencePreview::Reference)?)?;
    let left = show(crop.present(&renderer, ReferencePreview::Split(0.))?)?;
    let right = show(crop.present(&renderer, ReferencePreview::Split(1.))?)?;
    let split = show(crop.present(&renderer, ReferencePreview::Split(0.5))?)?;
    let heat = show(crop.present(&renderer, ReferencePreview::Error(0.1))?)?;
    let noise = show(crop.present(&renderer, ReferencePreview::Noise(0.02))?)?;
    let confidence = show(crop.present(&renderer, ReferencePreview::Confidence(0.02))?)?;
    assert_ne!(noise, confidence);
    assert_eq!(reference, left);
    assert_eq!(live, right);
    let mut changed = 0;
    for (i, &pixel) in live.iter().enumerate() {
        let (x, y) = (i % 61, i / 61);
        if (16..45).contains(&x) && (7..32).contains(&y) {
            assert_eq!(split[i], if x >= 31 { reference[i] } else { pixel });
            if reference[i] != pixel && heat[i] != pixel {
                changed += 1;
            }
        } else {
            assert_eq!(reference[i], pixel);
            assert_eq!(split[i], pixel);
            assert_eq!(heat[i], pixel);
            assert_eq!(noise[i], pixel);
            assert_eq!(confidence[i], pixel);
        }
    }
    assert!(changed > 0);
    assert_eq!(crop.samples(), 8);
    assert_eq!(small, crop.read_linear()?);
    assert_eq!(before, d.read_f32(renderer.ray_output().unwrap())?);
    // A point readback and replay must preserve the film even on a sky miss.
    let sky = full.inspect_pixel(&renderer, [0, 0], 0.01)?;
    assert_eq!(sky.sample_count, 8);
    assert!(sky.replay.events.is_empty());
    assert_eq!(sky.relative_noise, Some(0.));
    assert_eq!(sky.confidence, 0.25);
    assert_eq!(large, full.read_linear()?);
    crop.restart();
    crop.advance(&renderer)?;
    assert_eq!(one, crop.read_linear()?);
    scene
        .render_rays(&mut renderer, &target, size, view, settings, &[])?
        .wait()?;
    assert!(crop.advance(&renderer).is_err());
    assert!(full.inspect_pixel(&renderer, [0, 0], 0.1).is_err());
    assert!(
        full.present(&renderer, ReferencePreview::Reference)
            .is_err()
    );
    ctx.check_validation()?;
    Ok(())
}
