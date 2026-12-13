use crate::{commands::Action, panel::Panel};
use anyhow::Result;
use gfx_ui::{
    build::{BuildContext, Widget},
    elements::{CanvasScene, CanvasView, DynChildren, Rect, Text},
    layout::StyleExt,
    macros::component,
    prelude::*,
    text::TextWeight,
};
use gfx_ui_shadcn::{
    button::{Button, ButtonEvents, ButtonProps, ButtonSize, ButtonVariant},
    theme::FONT_FAMILY,
};
use gfx_ui_shadcn::{checkable::ChangeDecision, dropdown_menu::*};

pub struct Close;
#[component(hierarchy:bar {identity {logo brand owner trigger settings} drag {file} window_actions {minimize maximize close}})]
pub struct TitleBar {
    #[child]
    bar: Rect,
    #[child]
    identity: Rect,
    #[child]
    logo: CanvasView,
    #[child]
    brand: Text,
    #[child]
    owner: DropdownMenu,
    #[child]
    trigger: DropdownMenuTrigger<Button>,
    #[child]
    window_actions: Rect,
    #[child]
    drag: Rect,
    #[child]
    file: Text,
    #[child]
    settings: Button,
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
            .height(px(42.))
            .flex_shrink(0.)
            .flex_direction(flex_row())
            .align_items(align_center())
            .gap(px(3.))
            .color(gfx_ui::Color::rgb(22, 25, 30));
        // Only non-interactive areas route presses into the system move loop.
        // gfx_ui handles double-click maximize, resize hit testing and Snap.
        self.bar.on_native_window_drag();
        for area in [&mut self.identity, &mut self.window_actions] {
            area.width(px(290.))
                .height(pct(100.))
                .flex_direction(flex_row())
                .align_items(align_center())
                .flex_shrink(0.);
            area.on_native_window_drag();
        }
        self.window_actions.justify_content(justify_flex_end());
        self.identity.pad_left(px(14.)).gap(px(9.));
        self.logo
            .width(px(22.))
            .height(px(24.))
            // CanvasView retains recorded commands until its scene binding changes.
            // Bind the recording itself so preview, cancel and save all repaint.
            .scene(panel.theme.tokens.map_state(|tokens| {
                CanvasScene::new(move |canvas, _| {
                    use gfx_ui::lib::peniko::{Color, kurbo::Point};
                    for (y, alpha) in [(16., 130), (11., 193), (6., 255)] {
                        let c = tokens.primary;
                        let color = Color::from_rgba8(c.r, c.g, c.b, alpha);
                        let points = [(2., y), (11., y + 4.5), (20., y)];
                        let shape = points.map(|(x, y)| Point::new(x, y));
                        canvas.push_polyline(&shape, 2.4, tileink::SdfLineCap::Round, color);
                        if y == 6. {
                            canvas.push_polyline(
                                &[shape[0], Point::new(11., 1.8), shape[2]],
                                2.4,
                                tileink::SdfLineCap::Round,
                                color,
                            );
                        }
                    }
                    Ok(())
                })
            }));
        self.logo.on_native_window_drag();
        self.brand
            .text("Tileink Studio".to_owned())
            .family(FONT_FAMILY)
            .weight(TextWeight::MEDIUM)
            .font_size(14.)
            .line_height(22.)
            .color(t.foreground);
        self.brand.on_native_window_drag();
        let menu = self.owner.context();
        let owner = panel.clone();
        self.owner.configure::<DynChildren, _>(
            ctx,
            &panel.theme,
            &DropdownMenuState::default(),
            DropdownMenuProps::default(),
            DropdownMenuEvents::default(),
            move |popup, _, menu| {
                popup
                    .surface_mut()
                    .shadows(crate::dock::elevation())
                    .min_width(px(254.))
                    .automation_id("file-menu");
                let body = popup.body();
                use crate::project::CommandId;
                let files = Action::FILES.map(Ok);
                for choice in files.into_iter().chain(
                    [
                        CommandId::New,
                        CommandId::Open,
                        CommandId::Build,
                        CommandId::Export,
                        CommandId::Console,
                        CommandId::Layout,
                    ]
                    .map(Err),
                ) {
                    let label = match choice {
                        Ok(a) => a.label(),
                        Err(c) => c.label(),
                    };
                    if matches!(choice, Ok(Action::Save) | Err(CommandId::New)) {
                        let theme = owner.theme.clone();
                        body.push_with::<DropdownMenuSeparator, _>(move |divider, _| {
                            divider.configure(&theme);
                            Ok(())
                        })
                        .map_err(anyhow::Error::from)?;
                    }
                    let p = owner.clone();
                    let binding = choice.ok().map(|a| p.settings.bindings[a as usize].clone());
                    let menu = menu.clone();
                    body.push_with::<DropdownMenuItem, _>(move |item, ctx| {
                        let theme = p.theme.clone();
                        let icon = crate::chrome::symbol(label)
                            .map(|svg| {
                                gfx_ui::elements::SvgDocument::parse(
                                    &svg,
                                    theme.tokens.get_val().popover_foreground,
                                )
                            })
                            .transpose()?;
                        item.configure(
                            ctx,
                            &theme,
                            &menu,
                            DropdownMenuItemProps {
                                icon,
                                ..DropdownMenuItemProps::new(label)
                            },
                            DropdownMenuItemEvents::new(move |_| {
                                match choice {
                                    Ok(a) => p.run_action(a)?,
                                    Err(c) => p.project_command(c)?,
                                };
                                Ok(ChangeDecision::Accept)
                            }),
                        )?;
                        item.automation_id(label).min_width(px(238.));
                        let Some(binding) = binding else {
                            return Ok(());
                        };
                        item.adornments()
                            .push_with::<DropdownMenuShortcut, _>(move |key, _| {
                                key.configure(&theme, &binding.get_ref());
                                key.root.text(&binding);
                                Ok(())
                            })
                            .map_err(anyhow::Error::from)?;
                        Ok(())
                    })
                    .map_err(anyhow::Error::from)?;
                }
                Ok(())
            },
        )?;
        self.trigger.configure(
            ctx,
            &panel.theme,
            &menu,
            ButtonProps {
                label: "File",
                size: ButtonSize::Sm,
                variant: ButtonVariant::Ghost,
                ..Default::default()
            },
            DropdownMenuTriggerEvents::default(),
        )?;
        self.trigger.automation_id("File");
        let p = panel.clone();
        self.settings.configure(
            ctx,
            &panel.theme,
            ButtonProps {
                label: "Settings",
                size: ButtonSize::Sm,
                variant: ButtonVariant::Ghost,
                ..Default::default()
            },
            ButtonEvents::new(move |_| p.toggle_settings()),
        )?;
        self.settings.automation_id("Settings");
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
            .color(gfx_ui::Color::rgb(186, 194, 206));
        self.file.automation_id("project-dirty");
        self.file.semantics_handle().set_name(&panel.file);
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
