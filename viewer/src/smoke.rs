use anyhow::{Result, ensure};
use gfx_ui::automation::UiAutomation;
use std::time::Duration;
mod session;
mod settings;
mod timeline;
mod workspace;
// A click can complete one frame before an overlay enters the accessibility
// tree. Wait for the specific command so slow validation frames are safe.
async fn select_command(ui: &UiAutomation, menu: &str, item: &str) -> Result<()> {
    ui.find_by_id(menu).await?.click().await?;
    ui.wait_for_id(item).visible().await?;
    ui.find_by_id(item).await?.click().await?;
    Ok(())
}
pub async fn satellite(ui: UiAutomation) -> Result<()> {
    ui.wait_for_id("Dock panel").visible().await?;
    ui.find_by_id("Material").await?.click().await?;
    ui.wait_for_id("Checker").visible().await?;
    ui.wait_until_idle(Duration::from_secs(5)).await?;
    ui.screenshot_full().await?.save(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/studio-satellite.png"),
    )?;
    ui.find_by_id("Dock panel").await?.click().await?;
    Ok(())
}
pub async fn exercise(ui: UiAutomation) -> Result<()> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target");
    let frame = |name: &str| dir.join(format!("studio-{name}.png"));
    let delay = Duration::from_secs(5);
    ui.wait_for_id("viewport").visible().await?;
    for id in ["title-drag", "Minimize", "Maximize or restore", "Close"] {
        ui.wait_for_id(id).visible().await?;
    }
    ui.wait_until_idle(delay).await?;
    let b = ui.find_by_id("viewport").await?.snapshot().await?.bounds;
    let c = (b.x + b.width * 0.5, b.y + b.height * 0.5);
    ui.screenshot_full().await?.save(frame("start"))?;
    if std::env::args_os().any(|arg| arg == "--particle-test") {
        for id in ["Add component", "Add ParticleEmitter"] {
            ui.find_by_id(id).await?.click().await?;
            ui.wait_until_idle(delay).await?;
        }
        ui.screenshot_full().await?.save(frame("emitter"))?;
        let r = ui
            .find_by_id("Radius curve")
            .await?
            .snapshot()
            .await?
            .bounds;
        ui.drag(
            (r.x + r.width * 0.35, r.y + 34.),
            (r.x + r.width * 0.35, r.y + 10.),
            10,
        )
        .await?;
        ui.wait_until_idle(delay).await?;
        ui.screenshot_full().await?.save(frame("flare"))?;
        ui.find_by_id("Undo").await?.click().await?;
        ui.wait_until_idle(delay).await?;
        ui.screenshot_full().await?.save(frame("undo-flare"))?;
        return Ok(());
    }
    if std::env::args_os().any(|arg| arg == "--terrain-test") {
        select_command(&ui, "Add", "Terrain").await?;
        ui.wait_for_id("Raise").visible().await?;
        ui.find_by_id("Focus").await?.click().await?;
        for (name, offset) in [("Raise", -12.), ("Sand", 10.), ("Scatter trees", 18.)] {
            ui.find_by_id(name).await?.click().await?;
            ui.wait_until_idle(delay).await?;
            ui.drag(
                (c.0 - 80., c.1 + offset),
                (c.0 + 105., c.1 + offset - 15.),
                20,
            )
            .await?;
            ui.wait_until_idle(delay).await?;
        }
        ui.screenshot_full().await?.save(frame("terrain"))?;
        ui.find_by_id("Undo").await?.click().await?;
        ui.wait_until_idle(delay).await?;
        ui.screenshot_full().await?.save(frame("sculpt"))?;
        ui.find_by_id("Redo").await?.click().await?;
        ui.wait_until_idle(delay).await?;
        ui.screenshot_full().await?.save(frame("regrow"))?;
        if std::env::args_os().any(|a| a == "--nav-test") {
            ui.find_by_id("Bake navigation").await?.click().await?;
            ui.wait_for_id("Route map").visible().await?;
            let r = ui.find_by_id("Route map").await?.snapshot().await?.bounds;
            for sign in [-1., 1.] {
                ui.click(
                    (r.x + r.width * 0.5 + sign * 68., r.y + 124. + sign * 60.),
                    gfx_ui::input::MouseButton::Left,
                )
                .await?;
                ui.wait_until_idle(delay).await?;
            }
            ui.screenshot_full().await?.save(frame("navmesh"))?;
        }
        return Ok(());
    }
    if std::env::args_os().any(|arg| arg == "--windows-test") {
        let drag = ui
            .find_by_id("hierarchy-drag")
            .await?
            .snapshot()
            .await?
            .bounds;
        ui.drag((drag.x + 25., drag.y + 8.), (b.x + b.width + 154., c.1), 16)
            .await?;
        ui.wait_for_id("Show Inspector tab").visible().await?;
        ui.wait_until_idle(delay).await?;
        ui.screenshot_full().await?.save(frame("stack"))?;
        ui.find_by_id("Show Inspector tab").await?.click().await?;
        ui.wait_for_id("Show Hierarchy tab").visible().await?;
        let h = ui.find_by_id("selection").await?.snapshot().await?.bounds;
        ui.drag((h.x + 18., h.y + 9.), (c.0, 49.), 12).await?;
        ui.wait_until_idle(delay).await?;
        let viewport = ui.find_by_id("viewport").await?.snapshot().await?.bounds;
        ensure!(
            viewport.y > b.y + 90.,
            "inspector did not split the upper dock"
        );
        ui.screenshot_full().await?.save(frame("split-top"))?;
        select_command(&ui, "File", "Reset layout").await?;
        ui.wait_until_idle(delay).await?;
        ui.find_by_id("Detach Inspector").await?.click().await?;
        ui.wait_for_id("Checker")
            .visible()
            .timeout(Duration::from_secs(30))
            .await?;
        ui.wait_until_idle(delay).await?;
        ui.screenshot_full().await?.save(frame("redocked"))?;
        return Ok(());
    }
    if std::env::args_os().any(|a| a == "--graph-test") {
        use gfx_ui::input::{Key, ModifiersState, NamedKey};
        let started = std::time::Instant::now();
        for item in ["Material", "Checker"] {
            ui.find_by_id(item).await?.click().await?;
            ui.wait_until_idle(delay).await?;
        }
        ui.wait_for_id("Graph 06   mix").visible().await?;
        // Readiness of the editor and readiness of a driver program are
        // independent. Keep the normal interaction deadline even on a cold GPU.
        ensure!(
            started.elapsed() < delay,
            "material graph interaction exceeded five seconds"
        );
        println!("Material editor ready in {:?}", started.elapsed());
        if let Some(loading) = ui.try_find_by_name("Compiling material…").await? {
            loading
                .wait_for_absent()
                .timeout(Duration::from_secs(60))
                .await?;
            ui.wait_until_idle(delay).await?;
        }
        println!("Material preview ready in {:?}", started.elapsed());
        ui.screenshot_full().await?.save(frame("nodes"))?;
        let source = ui
            .find_by_id("Graph 03   checker")
            .await?
            .snapshot()
            .await?
            .bounds;
        let output = ui.find_by_id("Graph Metal").await?.snapshot().await?.bounds;
        ui.drag(
            (source.x + 25., source.y + 12.),
            (output.x + 24., output.y + 12.),
            12,
        )
        .await?;
        ui.wait_until_idle(delay).await?;
        ui.wait_for_id("Input A").visible().await?;
        ensure!(
            ui.find_by_id("Input C").await.is_err(),
            "drop on metal did not select the linked checker node"
        );
        ui.screenshot_full().await?.save(frame("wired"))?;
        ui.find_by_id("Graph 05   rgb").await?.click().await?;
        ui.wait_for_id("Node color").visible().await?;
        ui.wait_until_idle(delay).await?;
        ui.screenshot_full().await?.save(frame("constant"))?;
        let field = ui.find_by_id("Shader source").await?;
        field.click().await?;
        ui.set_modifiers(if cfg!(target_os = "macos") {
            ModifiersState::SUPER
        } else {
            ModifiersState::CONTROL
        })
        .await?;
        ui.press_key(Key::Character("a".into())).await?;
        ui.set_modifiers(ModifiersState::empty()).await?;
        ui.type_text("color=mul(abs(normal),rgb(1,0.3,0.6));metal=0.25")
            .await?;
        ui.press_key(Key::Named(NamedKey::Enter)).await?;
        ui.wait_for_id("Graph 00   normal").visible().await?;
        ui.wait_until_idle(delay).await?;
        ui.screenshot_full().await?.save(frame("shader"))?;
        ui.find_by_id("Undo").await?.click().await?;
        ui.wait_for_id("Graph 03   checker").visible().await?;
        ui.find_by_id("Back to assets").await?.click().await?;
        ui.wait_for_id("In scene").visible().await?;
        return Ok(());
    }
    if std::env::args_os().any(|a| a == "--profile-test") {
        let mut before = String::new();
        for name in ["Profiler", "Split view"] {
            ui.find_by_id(name).await?.click().await?;
            ui.wait_until_idle(delay).await?;
            let counters = ui
                .find_by_id("Profile counters")
                .await?
                .snapshot()
                .await?
                .name
                .unwrap_or_default();
            let width = counters.split_whitespace().next().unwrap_or_default();
            ensure!(
                !width.is_empty() && width != before,
                "Stale capture after {name}: {counters}"
            );
            before = width.to_string();
        }
        ui.wait_for_id("Profile Game").visible().await?;
        ui.screenshot_full().await?.save(frame("profiler"))?;
        ui.find_by_id("Resources").await?.click().await?;
        ui.wait_until_idle(delay).await?;
        let summary = ui
            .find_by_id("Profile counters")
            .await?
            .snapshot()
            .await?
            .name
            .unwrap_or_default();
        ensure!(
            summary.contains("Uploads") && summary.contains("temporary"),
            "missing resource totals: {summary}"
        );
        // A second line used to be clipped by the fixed-height profiler footer.
        ensure!(
            summary.chars().count() <= 108,
            "resource footer wraps: {summary}"
        );
        ui.screenshot_full().await?.save(frame("resource-graph"))?;
        ui.find_by_id("Resources").await?.click().await?;
        for name in ["Profile Game", "Play"] {
            ui.find_by_id(name).await?.click().await?;
        }
        ui.wait_for_id("Pause").visible().await?;
        ui.find_by_id("Freeze").await?.click().await?;
        ui.find_by_id("Pause").await?.click().await?;
        ui.wait_until_idle(delay).await?;
        let details = ui
            .find_by_id("Pass labels")
            .await?
            .snapshot()
            .await?
            .name
            .unwrap_or_default();
        ensure!(
            details.contains("Lighting") || details.contains("Opaque HDR"),
            "Empty pass capture {details:?}"
        );
        ui.screenshot_full().await?.save(frame("profile-game"))?;
        for name in ["Live", "Stop", "Profiler"] {
            ui.find_by_id(name).await?.click().await?;
            ui.wait_until_idle(delay).await?;
        }
        return Ok(());
    }
    if std::env::args_os().any(|a| a == "--wind-test") {
        for id in ["Lantern arm", "Focus", "TwoBoneIk", "Skeleton    Off"] {
            ui.find_by_id(id).await?.click().await?;
            ui.wait_until_idle(delay).await?;
        }
        ui.wait_for_id("Skeleton    On").visible().await?;
        ui.screenshot_full().await?.save(frame("skeleton"))?;
    }
    if std::env::args_os().any(|a| a == "--play-test") {
        ui.find_by_id("Play").await?.click().await?;
        ui.wait_for_id("Pause").visible().await?;
        ui.wait_for_id("game-viewport").visible().await?;
        ui.find_by_id("Pause").await?.click().await?;
        ui.wait_until_idle(delay).await?;
        ui.screenshot_full().await?.save(frame("project-split"))?;
        ui.find_by_id("Split view").await?.click().await?;
        ui.find_by_id("Step").await?.click().await?;
        ui.wait_until_idle(delay).await?;
        ui.screenshot_full().await?.save(frame("project-game"))?;
        let islands = std::env::args_os().any(|a| a == "--island-test");
        if islands || std::env::args_os().any(|a| a == "--wind-test") {
            session::journey(&ui, &frame, islands).await?;
        }
        if std::env::args_os().any(|a| a == "--menu-test") {
            session::menu(&ui, &frame).await?;
        }
        ui.find_by_id("Stop").await?.click().await?;
        ui.wait_for_id("Play").visible().await?;
        return Ok(());
    }
    if std::env::args_os().any(|a| a == "--asset-test") {
        ui.wait_for_id("Files  1").visible().await?;
        ui.find_by_id("Files  1").await?.click().await?;
        ui.wait_until_idle(delay).await?;
        ui.screenshot_full().await?.save(frame("browser"))?;
        let entry = ui
            .find_by_id("WaterBottle.glb")
            .await?
            .snapshot()
            .await?
            .bounds;
        ui.drag(
            (entry.x + entry.width * 0.5, entry.y + entry.height * 0.5),
            c,
            12,
        )
        .await?;
        ui.wait_for_id("WaterBottle.glb").visible().await?;
        ui.find_by_id("In scene").await?.click().await?;
        ui.wait_for_id("Place WaterBottle.glb").visible().await?;
        ui.wait_until_idle(delay).await?;
        ui.screenshot_full().await?.save(frame("imported"))?;
        ui.find_by_id("Undo").await?.click().await?;
        ui.wait_until_idle(delay).await?;
        ensure!(
            ui.find_by_id("Place WaterBottle.glb").await.is_err(),
            "drag must import once"
        );
        return Ok(());
    }
    if std::env::args_os().any(|a| a == "--console-test") {
        select_command(&ui, "File", "Console and terminal").await?;
        ui.wait_until_idle(delay).await?;
        ui.screenshot_full().await?.save(frame("console"))?;
        ui.find_by_id("Terminal").await?.click().await?;
        ui.wait_for_id("terminal-input").visible().await?;
        ui.find_by_id("terminal-input").await?.click().await?;
        ui.type_text("echo Tileink").await?;
        ui.press_key(gfx_ui::input::Key::Named(gfx_ui::input::NamedKey::Enter))
            .await?;
        // Release the text caret before waiting for an idle frame.
        let log = ui.find_by_id("build-log").await?;
        log.click().await?;
        let deadline = std::time::Instant::now() + delay;
        while !log
            .snapshot()
            .await?
            .name
            .as_deref()
            .is_some_and(|s| s.lines().any(|l| l.trim() == "Tileink"))
        {
            ensure!(
                std::time::Instant::now() < deadline,
                "terminal did not echo the command result"
            );
        }
        ui.wait_until_idle(delay).await?;
        ui.screenshot_full().await?.save(frame("shell"))?;
        ui.find_by_id("End shell").await?.click().await?;
        return Ok(());
    }
    if std::env::args_os().any(|a| a == "--workspace-test") {
        return workspace::exercise(&ui, &frame).await;
    }
    if std::env::args_os().any(|a| a == "--timeline-test") {
        return timeline::exercise(&ui, &frame).await;
    }
    if std::env::args_os().any(|a| a == "--physics-test") {
        for name in [
            "Add component",
            "Add PhysicsBody",
            "Body",
            "Body · Character",
            "Collider",
            "Collider · Capsule",
        ] {
            ui.wait_for_id(name).visible().await?;
            ui.find_by_id(name).await?.click().await?;
            ui.wait_until_idle(delay).await?;
        }
        for name in ["Total height", "Jump speed", "Slope limit °"] {
            ui.wait_for_id(name).visible().await?;
        }
        ui.screenshot_full().await?.save(frame("physics"))?;
        return Ok(());
    }
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    if std::env::args_os().any(|a| a == "--gpu-views-test") {
        for (control, check, name) in [
            ("Render", "GPU diagnostics…", ""),
            ("GPU diagnostics…", "Meshlets", ""),
            ("Meshlets", "LOD", "clusters"),
            ("LOD", "Pages", "lod"),
            ("Pages", "Overdraw", "residency"),
            ("Overdraw", "Material cost", "overdraw"),
            ("Material cost", "Lit", "cost"),
            ("Lit", "Normals", "restored"),
        ] {
            ui.find_by_id(control).await?.click().await?;
            // A cold diagnostic pipeline can compile on the first view.
            ui.wait_until_idle(Duration::from_secs(45)).await?;
            ui.wait_for_id(check).visible().await?;
            if !name.is_empty() {
                ui.screenshot_full().await?.save(frame(name))?;
            }
        }
        return Ok(());
    }
    if std::env::args_os().any(|a| a == "--sampling-test") {
        for (button, check, capture) in [
            ("Render", "AA   TAA", ""),
            ("Sampling…", "Thin geometry    On", "sampling"),
            ("Thin geometry    On", "Thin geometry    Off", ""),
            ("Game camera", "Thin geometry    On", ""),
            ("Auto", "Target fps", "auto"),
            ("Scene camera", "Thin geometry    Off", ""),
            ("Thin geometry    Off", "Thin geometry    On", ""),
            ("Game camera", "Target fps", ""),
            ("Custom", "SMAA", ""),
            ("SMAA", "Thin geometry    On", "manual"),
        ] {
            ui.find_by_id(button).await?.click().await?;
            ui.wait_for_id(check).visible().await?;
            ui.wait_until_idle(delay).await?;
            if !capture.is_empty() {
                ui.screenshot_full().await?.save(frame(capture))?;
            }
        }
        return Ok(());
    }
    if std::env::args_os().any(|a| a == "--lighting-test") {
        for (button, check, capture) in [
            ("Render", "Lighting", ""),
            ("Lighting", "Physical sky    Off", ""),
            ("Physical sky    Off", "Haze", "daylight"),
            ("Shadows", "Shadows   On", ""),
            ("Shadows   On", "Show cascades    Off", "shadows"),
            ("Show cascades    Off", "Show cascades    On", "splits"),
            ("Show cascades    On", "Show cascades    Off", ""),
            ("Water", "Ocean surface    Off", ""),
            ("Ocean surface    Off", "Wind (m/s)", "ocean"),
            (
                "Planar reflection    Off",
                "Planar reflection    On",
                "mirror",
            ),
            ("Lighting", "Physical sky    On", ""),
            ("Physical sky    On", "Physical sky    Off", ""),
            ("Undo", "Physical sky    On", ""),
            ("Water", "Ocean surface    On", ""),
        ] {
            ui.find_by_id(button).await?.click().await?;
            ui.wait_for_id(check).visible().await?;
            ui.wait_until_idle(delay).await?;
            if !capture.is_empty() {
                ui.screenshot_full().await?.save(frame(capture))?;
            }
        }
        return Ok(());
    }
    if std::env::args_os().any(|a| a == "--ray-test") {
        for (button, check, capture) in [
            ("Render", "Lighting", ""),
            ("Lighting", "Ray tracing…", ""),
            ("Ray tracing…", "Ray shadows    Off", "raster"),
            ("Ray shadows    Off", "Ray shadows    On", "rtshadows"),
            (
                "Ray reflections    Off",
                "Ray reflections    On",
                "rtreflect",
            ),
            ("Ray GI    Off", "Ray GI    On", "hybrid"),
        ] {
            ui.find_by_id(button).await?.click().await?;
            ui.wait_for_id(check).visible().await?;
            ui.wait_until_idle(delay).await?;
            if !capture.is_empty() {
                ui.screenshot_full().await?.save(frame(capture))?;
            }
        }
        if std::env::args_os().any(|a| a == "--rr-test") {
            for (id, capture) in [
                ("DLSS Ray Reconstruction    Off", "rr-auto"),
                ("D", "rr-d"),
                ("E", "rr-e"),
                ("F", "rr-f"),
                ("Quality", "sr-quality"),
                ("Balanced", "sr-balanced"),
                ("Perf.", "sr-performance"),
                ("DLSS Ray Reconstruction    On", "rr-back"),
            ] {
                if capture.starts_with("sr-") && !std::env::args_os().any(|a| a == "--sr-test") {
                    continue;
                }
                ui.find_by_id(id).await?.click().await?;
                ui.wait_until_idle(delay).await?;
                ui.screenshot_full().await?.save(frame(capture))?;
            }
        }
        return Ok(());
    }
    if std::env::args_os().any(|a| a == "--gi-test") {
        for (button, check, capture) in [
            ("Render", "Lighting", ""),
            ("Lighting", "Dynamic GI    Off", "direct"),
            ("Dynamic GI    Off", "GI diffuse", "dynamic"),
            ("Isolate GI    Off", "Isolate GI    On", "irradiance"),
            ("Isolate GI    On", "Isolate GI    Off", ""),
            ("Dynamic GI    On", "Bake lighting", ""),
            ("Bake lighting", "Clear bake", "gpu-bake"),
            ("Clear bake", "Bake lighting", ""),
        ] {
            ui.find_by_id(button).await?.click().await?;
            ui.wait_for_id(check).visible().await?;
            ui.wait_until_idle(delay).await?;
            if !capture.is_empty() {
                ui.screenshot_full().await?.save(frame(capture))?;
            }
        }
        return Ok(());
    }
    if std::env::args_os().any(|a| a == "--bake-test") {
        ui.find_by_id("Render").await?.click().await?;
        ui.wait_for_id("Lighting").visible().await?;
        ui.find_by_id("Lighting").await?.click().await?;
        ui.wait_until_idle(delay).await?;
        let rect = ui
            .find_by_id("Fill and rim")
            .await?
            .snapshot()
            .await?
            .bounds;
        ui.click(
            (rect.x + rect.width * 0.68, rect.y + rect.height * 0.5),
            gfx_ui::input::MouseButton::Left,
        )
        .await?;
        ui.wait_until_idle(delay).await?;
        ui.screenshot_full().await?.save(frame("punctual"))?;
        ui.find_by_id("Local shadows    Off").await?.click().await?;
        ui.wait_for_id("Local shadows    On").visible().await?;
        ui.wait_until_idle(delay).await?;
        ui.screenshot_full().await?.save(frame("local"))?;
        ui.find_by_id("Bake lighting").await?.click().await?;
        ui.wait_for_id("Probe specular").visible().await?;
        ui.wait_until_idle(delay).await?;
        ui.screenshot_full().await?.save(frame("baked"))?;
        ui.find_by_id("Clear bake").await?.click().await?;
        ui.wait_for_id("Bake lighting").visible().await?;
        ui.find_by_id("Undo").await?.click().await?;
        ui.wait_for_id("Baked diffuse").visible().await?;
        return Ok(());
    }
    if std::env::args_os().any(|a| a == "--effects-test") {
        ui.find_by_id("Render").await?.click().await?;
        ui.wait_for_id("GTAO radius").visible().await?;
        ui.wait_until_idle(delay).await?;
        ui.screenshot_full().await?.save(frame("fx-off"))?;
        // A loaded project can already have effects enabled on both views.
        let game_bloom = async || -> Result<_> {
            ui.find_by_id("Game effects").await?.click().await?;
            ui.wait_until_idle(delay).await?;
            Ok(ui.find_by_id("Bloom readout").await?.snapshot().await?.name)
        };
        let original = game_bloom().await?;
        ensure!(original.is_some(), "No Game bloom value");
        ui.find_by_id("Scene effects").await?.click().await?;
        ui.wait_until_idle(delay).await?;
        for (name, fraction) in [
            ("GTAO radius", 0.38),
            ("SSR", 0.90),
            ("Bloom", 0.21),
            ("Defocus (px)", 0.23),
            ("Motion blur", 0.5),
            ("Fog density", 0.15),
        ] {
            let readout = format!("{name} readout");
            let before = ui.find_by_id(&readout).await?.snapshot().await?.name;
            let rect = ui.find_by_id(name).await?.snapshot().await?.bounds;
            ui.click(
                (rect.x + rect.width * fraction, rect.y + rect.height * 0.5),
                gfx_ui::input::MouseButton::Left,
            )
            .await?;
            ui.wait_until_idle(delay).await?;
            let after = ui.find_by_id(&readout).await?.snapshot().await?.name;
            ensure!(
                after.is_some() && before != after,
                "Clicking the middle of {name} did not change the value {before:?} at {rect:?}"
            );
        }
        for label in ["Low", "Ultra"] {
            ui.find_by_id(&format!("Fog quality {label}"))
                .await?
                .click()
                .await?;
            ui.wait_until_idle(delay).await?;
            ui.screenshot_full()
                .await?
                .save(frame(&format!("fog-{label}")))?;
        }
        ui.screenshot_full().await?.save(frame("fx-lit"))?;
        ui.drag(c, (c.0 + 89., c.1 - 42.), 8).await?;
        ui.wait_until_idle(delay).await?;
        ui.screenshot_full().await?.save(frame("fx-orbit"))?;
        ensure!(game_bloom().await? == original, "Scene bloom reached Game");
        ui.screenshot_full().await?.save(frame("fog-game"))?;
        ui.find_by_id("Split view").await?.click().await?;
        ui.wait_until_idle(delay).await?;
        ui.screenshot_full().await?.save(frame("fx-split"))?;
        return Ok(());
    }
    if std::env::args_os().any(|a| a == "--ui-test") {
        select_command(&ui, "Add", "UI element").await?;
        ui.wait_for_id("On click").visible().await?;
        ui.wait_until_idle(delay).await?;
        ui.drag(c, (c.0 - 120., c.1 - 140.), 12).await?;
        ui.wait_until_idle(delay).await?;
        for field in [
            "Text",
            "On click",
            "Position X",
            "Size W",
            "Background",
            "Font size",
        ] {
            let bounds = ui.find_by_id(field).await?.snapshot().await?.bounds;
            ensure!(
                (24.0..=27.0).contains(&bounds.height),
                "{field} has inconsistent input height {}",
                bounds.height
            );
        }
        ui.screenshot_full().await?.save(frame("ui-edit"))?;
        ui.find_by_id("On click").await?.click().await?;
        ui.wait_for_id("On click · Hide this element")
            .visible()
            .await?;
        ui.wait_until_idle(delay).await?;
        ui.screenshot_full().await?.save(frame("ui-events"))?;
        ui.find_by_id("On click · Hide this element")
            .await?
            .click()
            .await?;
        ui.wait_until_idle(delay).await?;
        ui.find_by_id("Background").await?.click().await?;
        ui.wait_for_id("Color hex").visible().await?;
        ui.wait_until_idle(delay).await?;
        let dialog = ui
            .find_by_id("Inspector color picker")
            .await?
            .snapshot()
            .await?
            .bounds;
        let swatch = ui.find_by_id("Background").await?.snapshot().await?.bounds;
        ensure!(
            dialog.x + dialog.width < swatch.x,
            "picker must float next to the inspector"
        );
        ui.screenshot_full().await?.save(frame("ui-picker"))?;
        ui.press_key(gfx_ui::input::Key::Named(gfx_ui::input::NamedKey::Escape))
            .await?;
        ui.wait_until_idle(delay).await?;
        ui.find_by_id("Background").await?.click().await?;
        ui.wait_for_id("Color hex").visible().await?;
        ui.click((b.x + 10., b.y + 10.), gfx_ui::input::MouseButton::Left)
            .await?;
        ui.wait_until_idle(delay).await?;
        ui.find_by_id("Background").await?.click().await?;
        ui.wait_for_id("Color hex").visible().await?;
        ui.find_by_id("Cancel color").await?.click().await?;
        ui.wait_until_idle(delay).await?;
        ui.wait_for_id("Background").visible().await?;
        ui.find_by_id("Background").await?.click().await?;
        ui.wait_for_id("Color hex").visible().await?;
        let hex = ui.find_by_id("Color hex").await?;
        hex.click().await?;
        let modifier = if cfg!(target_os = "macos") {
            gfx_ui::input::ModifiersState::SUPER
        } else {
            gfx_ui::input::ModifiersState::CONTROL
        };
        ui.set_modifiers(modifier).await?;
        ui.press_key(gfx_ui::input::Key::Character("a".into()))
            .await?;
        ui.set_modifiers(gfx_ui::input::ModifiersState::empty())
            .await?;
        ui.type_text("#3656A6FF").await?;
        // The focused caret keeps repainting until focus moves to Apply.
        ui.find_by_id("Apply color").await?.click().await?;
        ui.wait_for_id("On click").visible().await?;
        ui.wait_until_idle(delay).await?;
        ui.screenshot_full().await?.save(frame("ui-custom"))?;
        ui.find_by_id("Play").await?.click().await?;
        ui.wait_for_id("Pause").visible().await?;
        ui.find_by_id("Pause").await?.click().await?;
        ui.wait_until_idle(delay).await?;
        ui.screenshot_full().await?.save(frame("ui-game"))?;
        ui.find_by_id("Stop").await?.click().await?;
        return Ok(());
    }
    if std::env::args_os().any(|a| a == "--blank-test") {
        select_command(&ui, "Add", "New scene").await?;
        ui.wait_for_id("Scene").visible().await?;
        ui.wait_until_idle(delay).await?;
        ui.screenshot_full().await?.save(frame("blank"))?;
        select_command(&ui, "Add", "Sphere").await?;
        ui.wait_for_id("Sphere").visible().await?;
        ui.wait_until_idle(delay).await?;
        ui.screenshot_full().await?.save(frame("sphere"))?;
        return Ok(());
    }
    if std::env::args_os().any(|a| a == "--dock-test") {
        let grip = ui
            .find_by_id("Resize panel 2")
            .await?
            .snapshot()
            .await?
            .bounds;
        ui.drag((grip.x + 5., grip.y + 3.), (grip.x + 5., grip.y - 61.), 12)
            .await?;
        ui.wait_until_idle(delay).await?;
        ensure!(
            ui.find_by_id("viewport")
                .await?
                .snapshot()
                .await?
                .bounds
                .height
                < b.height - 30.,
            "asset shelf did not resize"
        );
        ui.screenshot_full().await?.save(frame("shelf"))?;
        let drag = ui
            .find_by_id("hierarchy-drag")
            .await?
            .snapshot()
            .await?
            .bounds;
        ui.drag((drag.x + 20., drag.y + 8.), (c.0, c.1 - 100.), 12)
            .await?;
        ui.wait_until_idle(delay).await?;
        let after = ui.find_by_id("viewport").await?.snapshot().await?.bounds;
        ensure!(
            after.width > b.width + 180.,
            "floating hierarchy must free the dock"
        );
        ui.screenshot_full().await?.save(frame("float"))?;
        select_command(&ui, "File", "Reset layout").await?;
        ui.wait_until_idle(delay).await?;
        ui.find_by_id("Add").await?.click().await?;
        ui.wait_until_idle(delay).await?;
        ui.screenshot_full().await?.save(frame("add"))?;
        ui.find_by_id("Cube").await?.click().await?;
        ui.wait_until_idle(delay).await?;
        ui.screenshot_full().await?.save(frame("cube"))?;
        let child = ui.find_by_id("Cube").await?.snapshot().await?.bounds;
        let parent = ui.find_by_id("Porcelain").await?.snapshot().await?.bounds;
        ui.drag(
            (child.x + 22., child.y + 10.),
            (parent.x + 22., parent.y + 10.),
            14,
        )
        .await?;
        ui.wait_until_idle(delay).await?;
        let moved = ui.find_by_id("Cube").await?.snapshot().await?.bounds;
        ensure!(moved.y < child.y, "drop must reparent the new node");
        ui.screenshot_full().await?.save(frame("parented"))?;
        ui.find_by_id("Collapse Porcelain").await?.click().await?;
        ui.wait_until_idle(delay).await?;
        ensure!(
            ui.find_by_id("Cube").await.is_err(),
            "child visible under collapsed parent"
        );
        ui.find_by_id("Expand Porcelain").await?.click().await?;
        ui.wait_until_idle(delay).await?;
        let item = ui.find_by_id("Cube").await?.snapshot().await?.bounds;
        ui.click(
            (item.x + 28., item.y + 10.),
            gfx_ui::input::MouseButton::Right,
        )
        .await?;
        ui.wait_for_id("Object Duplicate").visible().await?;
        ui.find_by_id("Object Duplicate").await?.hover().await?;
        ui.wait_until_idle(delay).await?;
        ui.screenshot_full().await?.save(frame("context"))?;
        ui.find_by_id("Object Duplicate").await?.click().await?;
        ui.wait_for_id("Cube copy").visible().await?;
        ui.wait_until_idle(delay).await?;
        ui.screenshot_full().await?.save(frame("copied"))?;
        return Ok(());
    }
    settings::settings(&ui, &frame).await?;
    ui.find_by_id("File").await?.click().await?;
    ui.wait_until_idle(delay).await?;
    for item in [
        "Open…",
        "Import model…",
        "Save",
        "Save as…",
        "New project…",
        "Open project…",
        "Build and open…",
    ] {
        ui.wait_for_id(item).visible().await?;
    }
    ensure!(
        ui.find_by_id("file-menu")
            .await?
            .snapshot()
            .await?
            .bounds
            .width
            >= 230.,
        "file shortcuts are clipped"
    );
    ui.find_by_id("Import model…").await?.hover().await?;
    ui.wait_until_idle(delay).await?;
    ui.screenshot_full().await?.save(frame("menu"))?;
    ui.press_key(gfx_ui::input::Key::Named(gfx_ui::input::NamedKey::Escape))
        .await?;
    ui.wait_until_idle(delay).await?;
    for action in ["Add component", "Add Annotation", "reviewed    Off"] {
        ui.find_by_id(action).await?.click().await?;
        ui.wait_until_idle(delay).await?;
    }
    ui.wait_for_id("reviewed    On").visible().await?;
    ui.find_by_id("label").await?.click().await?;
    ui.type_text("Studio hero").await?;
    ui.press_key(gfx_ui::input::Key::Named(gfx_ui::input::NamedKey::Enter))
        .await?;
    ui.wait_until_idle(delay).await?;
    ui.screenshot_full().await?.save(frame("components"))?;
    for _ in 0..3 {
        ui.find_by_id("Undo").await?.click().await?;
        ui.wait_until_idle(delay).await?;
    }
    // Running frames never become idle. Pause before waiting for convergence.
    session::session(&ui, &frame).await?;
    // Exercise selection in both directions, then edit the same Bevy entity
    // using hierarchy, inspector and document commands before navigating.
    let selection = ui.find_by_id("selection").await?;
    let initial = selection.snapshot().await?.name;
    ensure!(
        initial.as_ref().is_some_and(|name| name.contains('#')),
        "inspector must identify distinct copies even if long names truncate"
    );
    if std::env::args_os().skip(1).all(|s| s == "--smoke") {
        ui.find_by_id("Place Fluted porcelain")
            .await?
            .click()
            .await?;
        ui.wait_until_idle(delay).await?;
        ui.screenshot_full().await?.save(frame("placed"))?;
        use gfx_ui::input::{Key, ModifiersState};
        let modifier = if cfg!(target_os = "macos") {
            ModifiersState::SUPER
        } else {
            ModifiersState::CONTROL
        };
        for (flag, dirty) in [
            (modifier, false),
            (modifier | ModifiersState::SHIFT, true),
            (modifier, false),
        ] {
            ui.set_modifiers(flag).await?;
            ui.press_key(Key::Character("z".into())).await?;
            ui.set_modifiers(ModifiersState::empty()).await?;
            ui.wait_until_idle(delay).await?;
            ensure!(
                ui.find_by_id("project-dirty")
                    .await?
                    .snapshot()
                    .await?
                    .name
                    .is_some_and(|v| v.contains('•'))
                    == dirty,
                "history shortcut did not change document revision"
            );
        }
        ui.find_by_id("Frame all").await?.click().await?;
        ui.wait_until_idle(delay).await?;
        use tileink_runtime::{
            editor::gizmo::{Gizmo, Tool},
            studio::Studio,
        };

        for (label, tool) in [
            ("Move", Tool::Move),
            ("Rotate", Tool::Rotate),
            ("Scale", Tool::Scale),
        ] {
            ui.find_by_id(label).await?.click().await?;
            ui.wait_until_idle(delay).await?;
            let g = {
                let mut reference = Studio::default();
                reference.prepare_view([b.width as u32, b.height as u32]);
                Gizmo::new(&reference, tool, glam::Vec2::new(b.width, b.height)).unwrap()
            };
            let to_screen = |v: glam::Vec2| (b.x + v.x, b.y + v.y);
            let (a, z) = if tool == Tool::Rotate {
                (g.curves[2][9], g.curves[2][20])
            } else {
                (g.curves[0][1], g.curves[0][1] + glam::Vec2::X * 40.)
            };
            ui.drag(to_screen(a), to_screen(z), 10).await?;
            ui.wait_until_idle(delay).await?;
            ui.screenshot_full().await?.save(frame(label))?;
            ensure!(
                ui.find_by_id("project-dirty")
                    .await?
                    .snapshot()
                    .await?
                    .name
                    .is_some_and(|v| v.contains('•')),
                "{label} did not commit a change"
            );
            ui.find_by_id("Undo").await?.click().await?;
            ui.wait_until_idle(delay).await?;
            ensure!(
                !ui.find_by_id("project-dirty")
                    .await?
                    .snapshot()
                    .await?
                    .name
                    .is_some_and(|v| v.contains('•')),
                "{label} left extra undo steps"
            );
        }
        ui.find_by_id("Move").await?.click().await?;
        ui.find_by_id("Foot").await?.click().await?;
        ui.wait_until_idle(delay).await?;
        ensure!(
            selection.snapshot().await?.name != initial,
            "tree did not select another entity"
        );
        ui.click(c, gfx_ui::input::MouseButton::Left).await?;
        ui.wait_until_idle(delay).await?;
        ensure!(
            selection.snapshot().await?.name == initial,
            "viewport did not select the center mesh"
        );
    }
    for (action, copy) in [
        ("Duplicate", true),
        ("Material", true),
        ("Delete", false),
        ("Undo", true),
        ("Redo", false),
        ("Undo", true),
        ("Undo", false),
        ("Transform", false),
    ] {
        ui.find_by_id(action).await?.click().await?;
        ui.wait_until_idle(delay).await?;
        let name = selection.snapshot().await?.name;
        if copy {
            ensure!(name != initial, "{action} failed to select the copy");
        }
        if action == "Material" {
            ui.screenshot_full().await?.save(frame("copy"))?;
        }
    }
    ensure!(
        selection.snapshot().await?.name == initial,
        "undo did not restore the selection"
    );
    ui.drag(c, (c.0 + 115., c.1 - 40.), 10).await?;
    ui.wait_until_idle(delay).await?;
    ui.screenshot_full().await?.save(frame("orbit"))?;
    ui.move_mouse(c).await?;
    ui.scroll(0., 1.).await?;
    ui.wait_until_idle(delay).await?;
    ui.screenshot_full().await?.save(frame("zoom"))?;
    for (name, next) in [("start", "orbit"), ("orbit", "zoom")] {
        let crop = |path| -> Result<_> {
            let im = image::open(path)?.into_rgba8();
            let (w, h) = im.dimensions();
            Ok(image::imageops::crop_imm(&im, w / 3, h / 3, w / 3, h / 3).to_image())
        };
        ensure!(
            crop(frame(name))? != crop(frame(next))?,
            "{next} did not change the viewport"
        );
    }
    for id in ["Hide selected", "Show selected", "Transform", "Render"] {
        ui.find_by_id(id).await?.click().await?;
        ui.wait_until_idle(delay).await?;
    }
    let prior = ui.find_by_id("stats").await?.snapshot().await?;
    ui.resize_logical(1200, 780).await?;
    ui.resize_from_edge(gfx_ui::automation::ResizeEdge::Right, 1220)
        .await?;
    ui.wait_until_idle(delay).await?;
    let grid = ui.find_by_id("Grid").await?.snapshot().await?.bounds;
    let view = ui.find_by_id("viewport").await?.snapshot().await?.bounds;
    ensure!(
        grid.x + grid.width <= ui.find_by_id("Play").await?.snapshot().await?.bounds.x
            && grid.x + grid.width <= view.x + view.width,
        "viewport tools clipped at narrow width"
    );
    ui.screenshot_full().await?.save(frame("render"))?;
    let after = ui.find_by_id("stats").await?.snapshot().await?;
    let before = prior.name.as_deref().and_then(|t| t.rsplit("     ").next());
    let current = after.name.as_deref().and_then(|t| t.rsplit("     ").next());
    ensure!(
        current.is_some_and(|t| t.contains('×')) && before != current,
        "stale measurements after resizing ({before:?}, {current:?})"
    );
    use tileink_runtime::studio::Filter;
    let mut aa = Filter::Taa;
    for _ in 0..Filter::ALL.len() {
        ui.find_by_id(format!("AA   {}", aa.label()))
            .await?
            .click()
            .await?;
        ui.wait_until_idle(delay).await?;
        let mut next = None;
        for candidate in Filter::ALL {
            if ui
                .find_by_id(format!("AA   {}", candidate.label()))
                .await
                .is_ok()
            {
                next = Some(candidate);
                break;
            }
        }
        let previous = aa;
        aa = next.ok_or_else(|| anyhow::anyhow!("AA selector unavailable"))?;
        ensure!(previous != aa, "AA selector did not advance");

        ui.wait_for_id(format!("AA   {}", aa.label()))
            .visible()
            .await?;
        ui.screenshot_full()
            .await?
            .save(frame(&format!("{aa:?}")))?;
        if aa == Filter::Taa {
            break;
        }
    }
    ensure!(aa == Filter::Taa, "incomplete AA cycle");
    let maximize = ui.find_by_id("Maximize or restore").await?;
    let width = ui
        .find_by_id("viewport")
        .await?
        .snapshot()
        .await?
        .bounds
        .width;
    maximize.click().await?;
    ui.wait_until_idle(delay).await?;
    ensure!(
        ui.find_by_id("viewport")
            .await?
            .snapshot()
            .await?
            .bounds
            .width
            != width,
        "window did not maximize"
    );
    maximize.click().await?;
    ui.wait_until_idle(delay).await?;
    Ok(())
}
