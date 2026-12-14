use super::*;
use gfx_ui::input::{Key, ModifiersState, MouseButton, NamedKey};
pub(super) async fn exercise(
    ui: &UiAutomation,
    frame: &impl Fn(&str) -> std::path::PathBuf,
) -> Result<()> {
    let delay = Duration::from_secs(8);
    for id in [
        "Add",
        "Cube",
        "Focus",
        "Add component",
        "Add Animator",
        "Record key",
    ] {
        ui.wait_for_id(id).visible().await?;
        ui.find_by_id(id).await?.click().await?;
        ui.wait_until_idle(delay).await?;
    }
    let b = ui
        .find_by_id("Keyframe ruler")
        .await?
        .snapshot()
        .await?
        .bounds;
    let at = |u: f32| (b.x + 12. + (b.width - 24.) * u, b.y + 39.);
    ui.click(at(0.8), MouseButton::Left).await?;
    ui.wait_until_idle(delay).await?;
    ui.find_by_id("Record key").await?.click().await?;
    ui.wait_until_idle(delay).await?;
    ui.find_by_id("Position X").await?.click().await?;
    ui.set_modifiers(if cfg!(target_os = "macos") {
        ModifiersState::SUPER
    } else {
        ModifiersState::CONTROL
    })
    .await?;
    ui.press_key(Key::Character("a".into())).await?;
    ui.set_modifiers(ModifiersState::empty()).await?;
    ui.type_text("0.5").await?;
    ui.press_key(Key::Named(NamedKey::Enter)).await?;
    ui.wait_until_idle(delay).await?;
    ui.screenshot_full().await?.save(frame("keys"))?;
    ui.drag(at(0.8), at(0.4), 9).await?;
    ui.wait_until_idle(delay).await?;
    ui.wait_for_id("Record key").visible().await?;
    for id in ["Add state", "Link to 0"] {
        ui.wait_for_id(id).visible().await?;
        ui.find_by_id(id).await?.click().await?;
        ui.wait_until_idle(delay).await?;
    }
    ui.wait_for_id("Target 0").visible().await?;
    ui.find_by_id("Fade (s)").await?.snapshot().await?;
    ui.screenshot_full().await?.save(frame("graph"))?;
    ui.find_by_id("Target 0").await?.click().await?;
    ui.wait_until_idle(delay).await?;
    let r = ui
        .find_by_id("Keyframe ruler")
        .await?
        .snapshot()
        .await?
        .bounds;
    ui.click(
        (r.x + 12. + (r.width - 24.) * 0.4, r.y + 39.),
        MouseButton::Left,
    )
    .await?;
    ui.wait_until_idle(delay).await?;
    ui.screenshot_full().await?.save(frame("scrub"))?;
    if std::env::args_os().any(|a| a == "--blend-test") {
        for id in ["Add event at playhead", "Blend input 1"] {
            ui.move_mouse((r.x + 85., r.y + 15.)).await?;
            ui.scroll(0., -18.).await?;
            ui.wait_until_idle(delay).await?;
            ui.find_by_id(id).await?.click().await?;
            ui.wait_until_idle(delay).await?;
        }
        ui.wait_for_id("Remove blend 0").visible().await?;
        ui.screenshot_full().await?.save(frame("blended"))?;
    }
    Ok(())
}
