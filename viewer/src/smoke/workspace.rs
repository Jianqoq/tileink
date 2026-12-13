use super::*;
use gfx_ui::input::{Key, ModifiersState as Mod, MouseButton, NamedKey};
pub(super) async fn exercise(
    ui: &UiAutomation,
    frame: &impl Fn(&str) -> std::path::PathBuf,
) -> Result<()> {
    let delay = Duration::from_secs(10);
    let modifier = if cfg!(target_os = "macos") {
        Mod::SUPER
    } else {
        Mod::CONTROL
    };
    ui.wait_for_id("Thumbnail Fluted porcelain")
        .visible()
        .await?;
    ui.screenshot_full().await?.save(frame("models"))?;
    ui.find_by_id("Search scene").await?.click().await?;
    ui.type_text("fOO").await?;
    ui.wait_for_id("Foot").visible().await?;
    ensure!(
        ui.find_by_id("Brass rim").await.is_err(),
        "search did not filter"
    );
    ui.screenshot_full().await?.save(frame("search"))?;
    ui.set_modifiers(modifier).await?;
    ui.press_key(Key::Character("a".into())).await?;
    ui.set_modifiers(Mod::empty()).await?;
    ui.press_key(Key::Named(NamedKey::Backspace)).await?;
    ui.wait_for_id("Porcelain").visible().await?;
    ui.find_by_id("Foot").await?.click().await?;
    ui.wait_until_idle(delay).await?;
    let b = ui.find_by_id("Porcelain").await?.snapshot().await?.bounds;
    ui.set_modifiers(modifier).await?;
    ui.click((b.x + 25., b.y + 10.), MouseButton::Left).await?;
    ui.set_modifiers(Mod::empty()).await?;
    ui.wait_until_idle(delay).await?;
    ui.find_by_id("Materials").await?.click().await?;
    ui.wait_until_idle(delay).await?;
    let slot = ui
        .find_by_id("Material slot 1")
        .await?
        .snapshot()
        .await?
        .bounds;
    let r = ui.find_by_id("Porcelain").await?.snapshot().await?.bounds;
    ui.drag((slot.x + 28., slot.y + 12.), (r.x + 30., r.y + 10.), 12)
        .await?;
    ui.wait_until_idle(delay).await?;
    ensure!(
        ui.find_by_id("project-dirty")
            .await?
            .snapshot()
            .await?
            .name
            .is_some_and(|s| s.contains('•')),
        "no material applied"
    );
    ui.screenshot_full().await?.save(frame("assigned"))?;
    ui.set_modifiers(modifier).await?;
    ui.press_key(Key::Character("d".into())).await?;
    ui.set_modifiers(Mod::empty()).await?;
    ui.wait_until_idle(delay).await?;
    for item in ["Porcelain copy", "Foot copy"] {
        ui.wait_for_id(item).visible().await?;
    }
    ui.screenshot_full().await?.save(frame("selection"))?;
    ui.press_key(Key::Named(NamedKey::Delete)).await?;
    ui.wait_until_idle(delay).await?;
    ensure!(
        ui.find_by_id("Foot copy").await.is_err() && ui.find_by_id("Porcelain copy").await.is_err(),
        "group deletion failed"
    );
    for _ in 0..3 {
        ui.find_by_id("Undo").await?.click().await?;
        ui.wait_until_idle(delay).await?;
    }
    ensure!(
        !ui.find_by_id("project-dirty")
            .await?
            .snapshot()
            .await?
            .name
            .is_some_and(|s| s.contains('•')),
        "one undo per operation"
    );
    Ok(())
}
