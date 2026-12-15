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
    studio.settings.environment = 0.5;
    let snapshot = studio.prepare_export();
    studio.settings.environment = 0.;
    let frozen = snapshot.trace_on(&ctx, [49, 31], 2, 3)?;
    assert!((frozen[0][0] - 2.).abs() < 1e-5 && frozen[0][2] < 0.2);
    studio.settings.environment = Studio::default().settings.environment;
    let mut reopened = tileink_runtime::editor::Loaded::open(&project)?.activate();
    assert_eq!(render(&mut reopened)?, lit);
    studio.environment_map = Some(Rc::new(open_exr));
    assert_eq!(render(&mut studio)?, lit);
    studio.settings.fill = 2.;
    let filled = render(&mut studio)?;
    assert_ne!(filled, lit);
    assert_eq!(before, studio.model.name);
    if std::env::var_os("TILEINK_SAVE_LIGHTING").is_some() {
        let backend = if cfg!(feature = "dx12") {
            "dx12"
        } else if cfg!(feature = "vulkan") {
            "vulkan"
        } else {
            "metal"
        };
        for (name, pixels) in [("studio", reference), ("hdr", lit), ("fill", filled)] {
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

#[test]
fn offline_camera_freezes_the_scene_and_tracks_light_changes() -> Result<(), Box<dyn Error>> {
    let ctx = graphics::context()?;
    let mut studio = Studio::default();
    studio.settings.environment = 0.;
    studio.settings.intensity = 5.;
    let lit = studio.prepare_export();
    studio.settings.intensity = 0.;
    let dark = studio.prepare_export();
    let size = [87, 61];
    assert!(lit.trace_on(&ctx, size, 0, 4).is_err());
    let frame = lit.trace_on(&ctx, size, 4, 3)?;
    assert_eq!(frame.len(), 87 * 61);
    assert!(frame.iter().flatten().all(|v| v.is_finite() && *v >= 0.));
    let unlit = dark.trace_on(&ctx, size, 4, 3)?;
    let energy = |pixels: &[[f32; 4]]| pixels.iter().map(|p| p[0] + p[1] + p[2]).sum::<f32>();
    assert!(energy(&frame) > energy(&unlit) + 1.);
    assert_eq!(frame[0][0], 0.);
    assert!(energy(&frame[30 * 87..31 * 87]) > 0.);
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn hybrid_direct_reflections_and_indirect_are_independent_and_reversible()
-> Result<(), Box<dyn Error>> {
    let ctx = graphics::context()?;
    let mut studio = Studio::default();
    studio.settings.filter = tileink_runtime::studio::Filter::Off;
    let render = |s: &mut Studio| -> Result<_, Box<dyn Error>> {
        let frame = s.render(&ctx, [199, 139])?;
        s.finish_frame()?;
        Ok(frame.readback()?.readback()?.pixels)
    };
    // Each effect must be compared to the same unshadowed reference.
    studio.settings.ray_shadows = false;
    let original = render(&mut studio)?;
    for mode in 0..3 {
        studio.settings.ray_shadows = mode == 0;
        studio.settings.ray_reflections = mode == 1;
        studio.settings.ray_gi = mode == 2;
        let first = render(&mut studio)?;
        assert!(first != original, "missing ray contribution for {mode}");
        for _ in 0..3 {
            render(&mut studio)?;
        }
        studio.reset_history();
        assert!(
            render(&mut studio)? == first,
            "history survived reset for {mode}"
        );
    }
    studio.settings.ray_gi = false;
    assert!(render(&mut studio)? == original);
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn real_time_camera_paths_can_return_to_hybrid() -> Result<(), Box<dyn Error>> {
    let ctx = graphics::context()?;
    let mut studio = Studio::default();
    studio.settings.filter = tileink_runtime::studio::Filter::Off;
    studio.settings.ray_shadows = false;
    let mut frame = |mode| -> Result<_, Box<dyn Error>> {
        studio.settings.lighting = mode;
        let t = studio.render(&ctx, [192, 144])?;
        studio.finish_frame()?;
        Ok(t.readback()?.readback()?.pixels)
    };
    use tileink_runtime::studio::LightingMode::*;
    let before = frame(Hybrid)?;
    assert!(before != frame(Path)?);
    assert!(before == frame(Hybrid)?);
    ctx.check_validation()?;
    Ok(())
}
#[test]
fn graph_preview_survives_history_and_serialization_and_rejects_cycles()
-> Result<(), Box<dyn Error>> {
    let ctx = graphics::context()?;
    let mut studio = Studio::default();
    let render = |s: &mut Studio| -> Result<_, Box<dyn Error>> {
        let image = s.render(&ctx, [251, 181])?;
        s.finish_frame()?;
        Ok(image.readback()?.readback()?.pixels)
    };
    let baseline = render(&mut studio)?;
    let mid = studio.material().unwrap();
    let graph =
        "grid=checker(mul(world,8));color=mix(base,rgb(1,0.05,0.02),grid);rough=grid".parse()?;
    studio.edit(None, |s| {
        s.model.materials[mid].shader = Some(std::sync::Arc::new(graph))
    });
    let edited = render(&mut studio)?;
    assert_ne!(edited, baseline);
    // A discrete shader replacement must start the same coverage cycle
    // as reopening the scene, even outside the graphical inspector.
    studio.reset_history();
    assert!(
        edited == render(&mut studio)?,
        "new material inherited the previous reconstruction history"
    );
    assert!(studio.undo());
    assert_eq!(render(&mut studio)?, baseline);
    assert!(studio.redo());
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("graph.tkscene");
    studio.save_scene(&path)?;
    let mut restored = tileink_runtime::editor::Loaded::open(&path)?.activate();
    assert_eq!(edited, render(&mut restored)?);
    let mut json: serde_json::Value = serde_json::from_slice(&std::fs::read(&path)?)?;
    json["scene"]["materials"][mid]["shader"] = "a=sin(a);color=a".into();
    std::fs::write(&path, serde_json::to_vec(&json)?)?;
    assert!(tileink_runtime::editor::Loaded::open(&path).is_err());
    ctx.check_validation()?;
    Ok(())
}
#[test]
fn thumbnail_follows_the_requested_physical_extent() -> Result<(), Box<dyn Error>> {
    let ctx = graphics::context()?;
    let mut studio = Studio::default();
    let mut cache = None;
    for size in [80, 136, 123] {
        let image = studio.thumbnail(&ctx, 0, size, &mut cache)?;
        assert_eq!(image.size(), (size, size));
    }
    ctx.check_validation()?;
    Ok(())
}
#[test]
fn temporal_supersampling_resolves_after_history_and_releases_it_on_switch()
-> Result<(), Box<dyn Error>> {
    use tileink_runtime::studio::Filter;
    let ctx = graphics::context()?;
    let mut s = Studio::default();
    let game = s.game_view.filter;
    for (filter, size) in [
        (Filter::Ssaa2, [151, 97]),
        (Filter::Ssaa2, [151, 97]),
        (Filter::Ssaa2, [171, 121]),
        (Filter::Ssaa2, [171, 121]),
        (Filter::Fsr, [171, 121]),
    ] {
        s.settings.filter = filter;
        let image = s.render(&ctx, size)?;
        s.finish_frame()?;
        assert_eq!(image.size(), (size[0], size[1]));
        assert_eq!(s.game_view.filter, game);
        let frame = s.profile(false).unwrap();
        let passes = frame.passes.iter().map(|p| p.label).collect::<Vec<_>>();
        assert_eq!(
            passes.contains(&"FSR"),
            filter == Filter::Fsr && ctx.supports_fsr()
        );
        assert_eq!(
            passes.last() == Some(&"Spatial resolve"),
            filter != Filter::Fsr
        );
        if filter == Filter::Ssaa2 {
            assert!(passes.ends_with(&["Spatial resolve"]));
        }
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn profile_pairs_real_passes_with_retired_view_and_ignores_uploads() -> Result<(), Box<dyn Error>> {
    let ctx = graphics::context()?;
    let mut s = Studio::default();
    s.settings.effects.bloom = 0.5;
    s.settings.filter = tileink_runtime::studio::Filter::Fsr;
    assert!(s.profile(false).is_none());
    for size in [[231, 169], [131, 87]] {
        let _image = s.render(&ctx, size)?;
        let (ms, bytes) = s.finish_frame()?;
        let f = s.profile(false).unwrap();
        assert_eq!(f.size, size);
        assert_eq!(f.attachment_bytes, bytes);
        assert_eq!(f.gpu().map(|t| t.as_secs_f64() * 1000.), ms);
        assert_eq!(ms.is_some(), ctx.capabilities().gpu_timestamps);
        assert!(f.draws() > 0 && f.instances > 0);
        assert!(
            f.passes
                .iter()
                .all(|p| p.offset + p.cpu <= f.cpu && p.label != "Other")
        );
        assert!(
            f.passes
                .iter()
                .any(|p| p.label == "Post effects" && p.draws == 0)
        );
        assert_eq!(
            f.passes.iter().any(|p| p.label == "FSR"),
            ctx.supports_fsr()
        );
        assert!(s.profile(true).is_none());
    }
    ctx.check_validation()?;
    Ok(())
}
