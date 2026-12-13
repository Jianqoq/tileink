use anyhow::{Result, ensure};
use gfx_ui::automation::UiAutomation;
use std::time::Duration;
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
    ui.screenshot_full().await?.save(frame("render"))?;
    let after = ui.find_by_id("stats").await?.snapshot().await?;
    let before = prior.name.as_deref().and_then(|t| t.rsplit("     ").next());
    let current = after.name.as_deref().and_then(|t| t.rsplit("     ").next());
    ensure!(
        current.is_some_and(|t| t.contains('×')) && before != current,
        "stale measurements after resizing ({before:?}, {current:?})"
    );
    use tileink_viewer::studio::Filter;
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
