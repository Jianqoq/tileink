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
        read_label("Game AA").await? == "SMAA" && read_label("Scene AA").await? == "FXAA",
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
        read_label("Game AA").await? == "FXAA" && read_label("Game resolution").await? == "100%",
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
        read_label("Scene AA").await? == "SMAA" && read_label("Game AA").await? == "FXAA",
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
    let tap = async |letter: &str, code: KeyCode| -> Result<()> {
        let key = Key::Character(letter.into());
        ui.key(KeyInput::pressed(key.clone()).with_physical_key(PhysicalKey::Code(code)))
            .await?;
        ui.key(KeyInput::released(key).with_physical_key(PhysicalKey::Code(code)))
            .await?;
        Ok(())
    };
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
    ui.click(center, MouseButton::Left).await?;
    ui.screenshot_full().await?;
    ui.screenshot_full().await?.save(frame("continue"))?;
    Ok(())
}
