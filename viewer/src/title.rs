use crate::panel::Panel;
use anyhow::Result;
use gfx_ui::{
    build::{BuildContext, Widget},
    elements::{DynChildren, Rect, Text},
    layout::StyleExt,
    macros::component,
    prelude::*,
    text::TextWeight,
};
use gfx_ui_shadcn::{
    button::{Button, ButtonEvents, ButtonProps, ButtonSize, ButtonVariant},
    theme::FONT_FAMILY,
};

pub struct Close;
#[component(hierarchy:bar {brand toolbar drag {file} minimize maximize close})]
pub struct TitleBar {
    #[child]
    bar: Rect,
    #[child]
    brand: Text,
    #[child]
    toolbar: DynChildren,
    #[child]
    drag: Rect,
    #[child]
    file: Text,
    #[child]
    minimize: Button,
    #[child]
    maximize: Button,
    #[child]
    close: Button,
}
impl TitleBar {
    pub fn configure(self: &mut Box<Self>, ctx: &mut BuildContext, panel: &Panel) -> Result<()> {
        let t = panel.theme.tokens.get_val();
        self.bar
            .height(px(48.))
            .flex_shrink(0.)
            .flex_direction(flex_row())
            .align_items(align_center())
            .gap(px(3.))
            .color(t.background);
        // Only non-interactive areas route presses into the system move loop.
        // gfx_ui handles double-click maximize, resize hit testing and Snap.
        self.bar.on_native_window_drag();
        self.brand
            .text("    Tileink Studio    ".to_owned())
            .family(FONT_FAMILY)
            .weight(TextWeight::MEDIUM)
            .font_size(15.)
            .line_height(24.)
            .color(t.foreground);
        self.brand.on_native_window_drag();
        self.toolbar
            .flex_direction(flex_row())
            .gap(px(4.))
            .flex_shrink(0.);
        panel.toolbar(&self.toolbar.handle())?;
        self.drag
            .flex_grow(1.)
            .min_width(px(32.))
            .height(pct(100.))
            .align_items(align_center())
            .justify_content(justify_center())
            .clip_children(true)
            .automation_id("title-drag");
        self.drag.on_native_window_drag();
        self.file
            .text(&panel.file)
            .font_size(13.)
            .family(FONT_FAMILY)
            .color(t.muted_foreground);
        self.file.on_native_window_drag();

        for (button, label, path, action) in [
            (
                &mut self.minimize,
                "Minimize",
                "M4 12h16",
                ButtonEvents::new(|e| e.set_minimized(true)),
            ),
            (
                &mut self.maximize,
                "Maximize or restore",
                "M5 5h14v14H5Z",
                ButtonEvents::new(|e| e.toggle_maximized()),
            ),
            (
                &mut self.close,
                "Close",
                "M5 5l14 14M19 5L5 19",
                ButtonEvents::new(|e| e.sender().send(Close)),
            ),
        ] {
            let icon = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="24" height="24" stroke="currentColor" stroke-width="1.7" fill="none"><path d="{path}"/></svg>"#
            );
            button.configure(
                ctx,
                &panel.theme,
                ButtonProps {
                    label: "",
                    accessible_name: Some(label),
                    leading_icon: Some(&icon),
                    size: ButtonSize::IconSm,
                    variant: ButtonVariant::Ghost,
                    ..Default::default()
                },
                action,
            )?;
            button.width(px(42.)).height(px(36.)).automation_id(label);
        }
        Ok(())
    }
}
