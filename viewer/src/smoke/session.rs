use anyhow::{Result, ensure};
use gfx_ui::automation::UiAutomation;
use std::time::Duration;
pub(super) async fn session(
    ui: &UiAutomation,
    frame: &impl Fn(&str) -> std::path::PathBuf,
) -> Result<()> {
    let delay = Duration::from_secs(5);
    let location = ui.find_by_id("view-output").await?;
    let initial_mode = location.snapshot().await?.name;
    ensure!(
        initial_mode
            .as_deref()
            .is_some_and(|s| s.contains("Edit") && !s.contains('\\')),
        "no active document"
    );
    ui.find_by_id("Split view").await?.click().await?;
    ui.wait_for_id("game-viewport").visible().await?;
    ui.wait_until_idle(delay).await?;
    let scene = ui.find_by_id("viewport").await?.snapshot().await?.bounds;
    let game = ui
        .find_by_id("game-viewport")
        .await?
        .snapshot()
        .await?
        .bounds;
    ensure!(
        scene.width > 150. && scene.x + scene.width <= game.x && game.width > 150.,
        "overlapping canvases"
    );
    let orbit = (scene.x + scene.width * 0.5, scene.y + scene.height * 0.5);
    ui.drag(orbit, (orbit.0 + 85., orbit.1 + 35.), 8).await?;
    ui.wait_until_idle(delay).await?;
    ui.find_by_id("Game AA").await?.click().await?;
    ui.find_by_id("Game resolution").await?.click().await?;
    ui.wait_until_idle(delay).await?;
    let read_label = async |id: &str| -> Result<_> {
        Ok(ui
            .find_by_id(id)
            .await?
            .snapshot()
            .await?
            .name
            .unwrap_or_default())
    };
    ensure!(
        read_label("Game AA").await? != "FSR Native AA"
            && read_label("Scene AA").await? == "FSR Native AA",
        "AA was linked"
    );
    ensure!(
        read_label("Game resolution").await? == "125%"
            && read_label("Scene resolution").await? == "100%",
        "output scales were linked"
    );
    ui.screenshot_full().await?.save(frame("dual"))?;
    for _ in 0..2 {
        ui.find_by_id("Undo").await?.click().await?;
    }
    ui.wait_until_idle(delay).await?;
    ensure!(
        read_label("Game AA").await? == "FSR Native AA"
            && read_label("Game resolution").await? == "100%",
        "undo failed to restore Game settings"
    );
    ui.find_by_id("Set game camera").await?.click().await?;
    ui.wait_for_id("Auto frame game").visible().await?;
    ui.find_by_id("Undo").await?.click().await?;
    ui.find_by_id("Split view").await?.click().await?;
    ui.find_by_id("Frame all").await?.click().await?;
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
    ui.wait_for_id("game-viewport").visible().await?;
    ui.wait_for_id("Scene-heading").visible().await?;
    ui.screenshot_full().await?.save(frame("playing"))?;
    ui.find_by_id("Pause").await?.click().await?;
    ui.wait_for_id("Resume").visible().await?;
    ui.wait_until_idle(delay).await?;
    ui.find_by_id("Scene resolution").await?.click().await?;
    ui.find_by_id("Scene AA").await?.click().await?;
    ui.wait_until_idle(delay).await?;
    ensure!(
        read_label("Scene AA").await? != "FSR Native AA"
            && read_label("Game AA").await? == "FSR Native AA",
        "paused AA was linked"
    );
    ui.screenshot_full().await?.save(frame("paused"))?;
    ui.find_by_id("Split view").await?.click().await?;
    ui.wait_until_idle(delay).await?;
    let single = ui
        .find_by_id("game-viewport")
        .await?
        .snapshot()
        .await?
        .bounds;
    ensure!(single.width > game.width * 2., "game was not maximized");
    ui.screenshot_full().await?.save(frame("solo"))?;
    ui.find_by_id("Split view").await?.click().await?;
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

    Ok(())
}

// Exercise the project through the actual canvas input bridge. Synthetic
// key presses must include the physical code read by Bevy's ButtonInput.
pub(super) async fn menu(
    ui: &UiAutomation,
    frame: &impl Fn(&str) -> std::path::PathBuf,
) -> Result<()> {
    use gfx_ui::input::{Key, KeyCode, KeyInput, MouseButton, PhysicalKey};
    let b = ui
        .find_by_id("game-viewport")
        .await?
        .snapshot()
        .await?
        .bounds;
    let center = (b.x + b.width * 0.5, b.y + b.height * 0.5 + 62.);
    ui.find_by_id("Resume").await?.click().await?;
    ui.wait_for_id("Pause").visible().await?;
    let press = async |key: Key, code: KeyCode| -> Result<()> {
        ui.key(KeyInput::pressed(key.clone()).with_physical_key(PhysicalKey::Code(code)))
            .await?;
        ui.key(KeyInput::released(key).with_physical_key(PhysicalKey::Code(code)))
            .await?;
        Ok(())
    };
    let tap = async |letter: &str, code: KeyCode| press(Key::Character(letter.into()), code).await;
    if std::env::args_os().any(|v| v == "--graphics-test") {
        use gfx_ui::input::NamedKey;
        ui.click(center, MouseButton::Left).await?;
        tap("g", KeyCode::KeyG).await?;
        ui.screenshot_full().await?;
        ui.screenshot_full().await?.save(frame("game-settings"))?;
        // Optional rows change the panel height. Wrap from the preset to
        // the bottom rows so a shorter menu can't turn a click into Apply.
        for (up, label) in [(false, "preset"), (true, "fog-profile"), (true, "budget")] {
            if up {
                press(Key::Named(NamedKey::ArrowUp), KeyCode::ArrowUp).await?;
            }
            press(Key::Named(NamedKey::ArrowRight), KeyCode::ArrowRight).await?;
            ui.screenshot_full().await?;
            ui.screenshot_full().await?.save(frame(label))?;
        }
        if std::env::args_os().any(|v| v == "--graphics-rays-test") {
            // Mouse coverage on devices exposing the full NRD + DLSS panel.
            for (y, label) in [(-77., "ray"), (19., "denoise")] {
                ui.click((center.0 + 100., center.1 - 62. + y), MouseButton::Left)
                    .await?;
                ui.screenshot_full().await?;
                ui.screenshot_full().await?.save(frame(label))?;
            }
        }
        press(Key::Named(NamedKey::Enter), KeyCode::Enter).await?;
        ui.screenshot_full().await?;
        ui.screenshot_full().await?.save(frame("applied"))?;
        return Ok(());
    }
    let night = std::env::args_os().any(|arg| arg == "--night-test");
    if night {
        ui.click((center.0, center.1 - 135.), MouseButton::Left)
            .await?;
        tap("2", KeyCode::Digit2).await?;
    } else {
        ui.click(center, MouseButton::Left).await?;
    }
    for _ in 0..2 {
        ui.screenshot_full().await?;
    }
    ui.screenshot_full().await?.save(frame("journey"))?;
    tap("e", KeyCode::KeyE).await?;
    ui.screenshot_full().await?;
    ui.screenshot_full().await?.save(frame("pulse"))?;
    if night {
        tap("Shift", KeyCode::ShiftLeft).await?;
        ui.screenshot_full().await?;
        ui.screenshot_full().await?.save(frame("dash"))?;
    }
    tap("p", KeyCode::KeyP).await?;
    ui.screenshot_full().await?;
    ui.screenshot_full().await?.save(frame("break"))?;
    if std::env::args_os().any(|a| a == "--rr-test") {
        for (x, y, label) in [
            (117., 152., "game-rr"),
            (130., 192., "game-f"),
            (-30., 152., "game-off"),
        ] {
            ui.click((center.0 + x, center.1 - 62. + y), MouseButton::Left)
                .await?;
            ui.screenshot_full().await?;
            ui.screenshot_full().await?.save(frame(label))?;
        }
    }
    ui.click(center, MouseButton::Left).await?;
    ui.screenshot_full().await?;
    ui.screenshot_full().await?.save(frame("continue"))?;
    Ok(())
}

/// Drive the project through the focused game viewport, including physical
/// key codes. Wait for simulation time instead of assuming a host frame rate.
pub(super) async fn journey(
    ui: &UiAutomation,
    frame: &impl Fn(&str) -> std::path::PathBuf,
    islands: bool,
) -> Result<()> {
    use gfx_ui::input::{Key, KeyCode, KeyInput, MouseButton, PhysicalKey};
    let time = async || -> Result<u32> {
        let code = ui
            .find_by_id("timecode")
            .await?
            .snapshot()
            .await?
            .name
            .unwrap_or_default();
        let part = code.split_whitespace().next().unwrap_or_default();
        Ok(part
            .split(':')
            .filter_map(|k| k.parse::<u32>().ok())
            .fold(0, |n, i| n * 60 + i))
    };
    let key = async |letter: &str, code: KeyCode, pressed: bool| -> Result<()> {
        let k = Key::Character(letter.into());
        ui.key(
            (if pressed {
                KeyInput::pressed(k)
            } else {
                KeyInput::released(k)
            })
            .with_physical_key(PhysicalKey::Code(code)),
        )
        .await?;
        Ok(())
    };
    let wait = async |target: u32| -> Result<()> {
        let start = std::time::Instant::now();
        while time().await? < target {
            ensure!(
                start.elapsed().as_secs() < 25,
                "simulation did not reach {target}"
            );
            ui.screenshot_full().await?;
        }
        Ok(())
    };
    ui.find_by_id("Resume").await?.click().await?;
    ui.wait_for_id("Pause").visible().await?;
    let b = ui
        .find_by_id("game-viewport")
        .await?
        .snapshot()
        .await?
        .bounds;
    ui.click(
        (b.x + b.width * 0.51, b.y + b.height * 0.5),
        MouseButton::Left,
    )
    .await?;
    if islands {
        let tap = async |letter: &str, code| -> Result<()> {
            key(letter, code, true).await?;
            key(letter, code, false).await?;
            wait(time().await? + 3).await
        };
        key("w", KeyCode::KeyW, true).await?;
        wait(time().await? + 43).await?;
        ui.screenshot_full().await?.save(frame("channel"))?;
        wait(time().await? + 64).await?;
        key("w", KeyCode::KeyW, false).await?;
        tap("e", KeyCode::KeyE).await?;
        ui.screenshot_full().await?.save(frame("landing"))?;
        tap("t", KeyCode::KeyT).await?;
        tap("b", KeyCode::KeyB).await?;
        key("w", KeyCode::KeyW, true).await?;
        let start = time().await?;
        wait(start + 207).await?;
        ui.screenshot_full().await?.save(frame("weather"))?;
        wait(start + 526).await?;
        key("w", KeyCode::KeyW, false).await?;
        tap("e", KeyCode::KeyE).await?;
        ui.screenshot_full().await?.save(frame("beacon"))?;
        return Ok(());
    }
    key("e", KeyCode::KeyE, true).await?;
    key("e", KeyCode::KeyE, false).await?;
    wait(time().await? + 4).await?;
    ui.screenshot_full().await?.save(frame("quest"))?;
    key("w", KeyCode::KeyW, true).await?;
    key("Shift", KeyCode::ShiftLeft, true).await?;
    let start = time().await?;
    wait(start + 42).await?;
    ui.screenshot_full().await?.save(frame("stride"))?;
    wait(start + 281).await?;
    key("Shift", KeyCode::ShiftLeft, false).await?;
    key("w", KeyCode::KeyW, false).await?;
    key("e", KeyCode::KeyE, true).await?;
    key("e", KeyCode::KeyE, false).await?;
    wait(time().await? + 12).await?;
    ui.find_by_id("Pause").await?.click().await?;
    ui.wait_for_id("Resume").visible().await?;
    ui.wait_until_idle(Duration::from_secs(5)).await?;
    ui.screenshot_full().await?.save(frame("bell"))?;
    Ok(())
}
