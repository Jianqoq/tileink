use anyhow::{Result, ensure};
use gfx_ui::automation::UiAutomation;
use std::time::Duration;
async fn settings(ui: &UiAutomation, frame: &impl Fn(&str) -> std::path::PathBuf) -> Result<()> {
    use gfx_ui::input::{Key, ModifiersState, NamedKey};
    let delay = Duration::from_secs(5);
    let file = ui.find_by_id("File").await?.snapshot().await?.bounds;
    let button = ui.find_by_id("Settings").await?.snapshot().await?;
    ensure!(
        button.bounds.x >= file.x + file.width
            && button.bounds.x < file.x + file.width + 20.
            && button.bounds.width > 50.,
        "Settings should follow File"
    );
    ui.find_by_id("Settings").await?.click().await?;
    ui.wait_for_id("Appearance").visible().await?;
    ui.wait_until_idle(delay).await?;
    let page = ui
        .find_by_id("settings-content")
        .await?
        .snapshot()
        .await?
        .bounds;
    let line = ui
        .find_by_id("settings-divider")
        .await?
        .snapshot()
        .await?
        .bounds;
    ensure!(
        (line.x - page.x).abs() < 0.5 && (line.width - page.width).abs() < 0.5,
        "settings footer divider must span the content pane"
    );
    let save = ui.find_by_id("Save settings").await?;
    ensure!(
        save.snapshot().await?.disabled,
        "initial Save should be disabled"
    );
    ui.screenshot_full().await?.save(frame("appearance"))?;
    ui.find_by_id("Violet").await?.click().await?;
    ui.wait_until_idle(delay).await?;
    ensure!(
        !save.snapshot().await?.disabled,
        "changed settings should enable Save"
    );
    ui.screenshot_full().await?.save(frame("draft"))?;
    ui.find_by_id("Cancel settings").await?.click().await?;
    ui.wait_for_id("viewport").visible().await?;
    ui.find_by_id("Settings").await?.click().await?;
    ui.wait_for_id("Appearance").visible().await?;
    ui.find_by_id("Teal").await?.click().await?;
    ensure!(save.snapshot().await?.disabled, "Cancel committed a change");
    ui.find_by_id("Blue").await?.click().await?;
    save.click().await?;
    ui.wait_until_idle(delay).await?;
    ensure!(
        save.snapshot().await?.disabled,
        "Save did not establish a new baseline"
    );
    ui.screenshot_full().await?.save(frame("saved"))?;
    ui.find_by_id("Teal").await?.click().await?;
    save.click().await?;
    for id in [
        "Blue",
        "Teal",
        "Compact hierarchy",
        "Compact hierarchy",
        "Viewport",
        "Floor grid",
        "Floor grid",
        "Playback",
        "30 fps",
        "60 fps",
        "Shortcuts",
    ] {
        ui.find_by_id(id).await?.click().await?;
        ui.wait_until_idle(delay).await?;
    }
    ensure!(
        save.snapshot().await?.disabled,
        "reverting preferences should disable Save"
    );
    ui.screenshot_full().await?.save(frame("shortcuts"))?;
    let ctrl = if cfg!(target_os = "macos") {
        ModifiersState::SUPER
    } else {
        ModifiersState::CONTROL
    };
    for (key, modifier) in [
        ("s", ctrl),
        ("y", ctrl),
        ("z", ctrl | ModifiersState::SHIFT),
    ] {
        ui.find_by_id("Shortcut Redo").await?.click().await?;
        ui.set_modifiers(modifier).await?;
        ui.press_key(Key::Character(key.into())).await?;
        ui.set_modifiers(ModifiersState::empty()).await?;
        let snapshot = ui.find_by_id("Shortcut Redo").await?.snapshot().await?;
        let wanted = if key == "y" { "Y" } else { "Shift+Z" };
        ensure!(
            matches!(&snapshot.value,Some(gfx_ui::semantics::AutomationValue::Text(v)) if v.ends_with(wanted)),
            "binding for {key} was {:?}",
            snapshot.value
        );
    }
    ensure!(
        save.snapshot().await?.disabled,
        "reverting shortcut should disable Save"
    );
    ui.find_by_id("Search settings").await?.click().await?;
    ui.type_text("zoom").await?;
    ui.wait_for_id("Invert zoom").visible().await?;
    ui.screenshot_full().await?.save(frame("search"))?;
    ui.press_key(Key::Named(NamedKey::Escape)).await?;
    ui.wait_for_id("viewport").visible().await?;
    ui.wait_until_idle(delay).await?;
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
    settings(&ui, &frame).await?;
    ui.find_by_id("File").await?.click().await?;
    ui.wait_until_idle(delay).await?;
    for item in ["Open…", "Import model…", "Save", "Save as…"] {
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
    let location = ui.find_by_id("view-output").await?;
    let initial_mode = location.snapshot().await?.name;
    ensure!(
        initial_mode
            .as_deref()
            .is_some_and(|s| s.contains("Edit") && !s.contains('\\')),
        "no active document"
    );
    ui.find_by_id("Play").await?.click().await?;
    ui.wait_for_id("Pause").visible().await?;
    ensure!(
        location
            .snapshot()
            .await?
            .name
            .is_some_and(|s| s.contains("Playing")),
        "missing playing state"
    );
    ui.screenshot_full().await?.save(frame("playing"))?;
    ui.find_by_id("Pause").await?.click().await?;
    ui.wait_for_id("Resume").visible().await?;
    ui.wait_until_idle(delay).await?;
    ui.screenshot_full().await?.save(frame("paused"))?;
    let counter = ui.find_by_id("timecode").await?;
    let paused = counter.snapshot().await?.name;
    ui.find_by_id("Step").await?.click().await?;
    ui.wait_until_idle(delay).await?;
    ui.screenshot_full().await?.save(frame("stepped"))?;
    let stepped = ui.find_by_id("timecode").await?.snapshot().await?.name;
    ensure!(
        paused != stepped
            && location
                .snapshot()
                .await?
                .name
                .is_some_and(|s| s.contains("Paused")),
        "Step must advance paused time"
    );
    ui.find_by_id("Resume").await?.click().await?;
    ui.wait_for_id("Pause").visible().await?;
    ui.find_by_id("Stop").await?.click().await?;
    ui.wait_for_id("Play").visible().await?;
    ui.wait_until_idle(delay).await?;
    ensure!(
        location.snapshot().await?.name == initial_mode,
        "Stop must restore edit mode"
    );
    ui.screenshot_full().await?.save(frame("stopped"))?;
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
    let mut aa = Filter::Fxaa;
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
        if aa == Filter::Fxaa {
            break;
        }
    }
    ensure!(aa == Filter::Fxaa, "incomplete AA cycle");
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
