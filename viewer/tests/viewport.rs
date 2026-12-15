use std::error::Error;
use tileink_runtime::studio::Studio;
#[path = "../../tests/support/graphics.rs"]
mod graphics;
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
