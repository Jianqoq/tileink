use anyhow::{Result, ensure};
use gfx_ui::automation::UiAutomation;
use std::time::Duration;
pub(super) async fn settings(
    ui: &UiAutomation,
    frame: &impl Fn(&str) -> std::path::PathBuf,
) -> Result<()> {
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
    let logo = |name: &str| -> Result<_> {
        let image = image::open(frame(name))?.to_rgba8();
        let scale = image.width() as f32 / 1440.;
        let [x, y, w, h] = [14., 9., 22., 24.].map(|v| (v * scale).round() as u32);
        Ok(image::imageops::crop_imm(&image, x, y, w, h).to_image())
    };
    let teal = logo("appearance")?;
    ui.find_by_id("Violet").await?.click().await?;
    ui.wait_until_idle(delay).await?;
    ensure!(
        !save.snapshot().await?.disabled,
        "changed settings should enable Save"
    );
    ui.screenshot_full().await?.save(frame("draft"))?;
    let violet = logo("draft")?;
    ensure!(teal != violet, "logo did not preview theme accent");
    ui.find_by_id("Cancel settings").await?.click().await?;
    ui.wait_for_id("viewport").visible().await?;
    ui.wait_until_idle(delay).await?;
    ui.screenshot_full().await?.save(frame("cancelled"))?;
    ensure!(
        logo("cancelled")? == teal,
        "Cancel did not restore the logo"
    );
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
    let blue = logo("saved")?;
    ensure!(
        blue != teal && blue != violet,
        "logo did not retain the saved accent"
    );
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
