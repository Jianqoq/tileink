//! Concrete property controls use the same reflected writes as other ECS
//! components. Array syntax and serialized enum names never reach the inputs.
use super::{Page, Panel};
use crate::properties::{FIELD_FONT, FIELD_HEIGHT, FIELD_LINE, compact, row, submit};
use anyhow::{Result, ensure};
use gfx_ui::{
    build::Widget,
    elements::{DynChildren, Rect, Text},
    layout::StyleExt,
    macros::component,
    prelude::*,
};
use gfx_ui_shadcn::{
    checkable::{ChangeDecision, CheckableEvents, CheckableState},
    input::{Input, InputProps, InputState},
    select::*,
    switch::{Switch, SwitchProps},
    theme::FONT_FAMILY,
};
use serde_json::{Value, json};
use std::rc::Rc;

#[component(hierarchy:root {text line})]
struct Heading {
    #[child]
    root: Rect,
    #[child]
    text: Text,
    #[child]
    line: Rect,
}
#[component(hierarchy:root {label x a y b})]
struct Pair {
    #[child]
    root: Rect,
    #[child]
    label: Text,
    #[child]
    x: Text,
    #[child]
    a: Input,
    #[child]
    y: Text,
    #[child]
    b: Input,
}
#[component(hierarchy:root {label select trigger})]
struct Choice {
    #[child]
    root: Rect,
    #[child]
    label: Text,
    #[child]
    select: Select<String>,
    #[child]
    trigger: SelectTrigger<String, SelectValue>,
}
#[component(hierarchy:root {text toggle})]
struct Flag {
    #[child]
    root: Rect,
    #[child]
    text: Text,
    #[child]
    toggle: Switch,
}
#[component(hierarchy:root {visible show enabled enable})]
struct Flags {
    #[child]
    root: Rect,
    #[child]
    visible: Text,
    #[child]
    show: Switch,
    #[child]
    enabled: Text,
    #[child]
    enable: Switch,
}

pub(super) fn number(v: f32) -> String {
    if v == 0. { "0".into() } else { v.to_string() }
}
pub(super) fn parsed(input: &str) -> Result<Value> {
    let v = input.trim().parse::<f32>()?;
    ensure!(v.is_finite(), "enter a finite number");
    Ok(json!(v))
}
impl Panel {
    pub(crate) fn group(&self, title: &'static str) -> Result<()> {
        let t = self.theme.tokens.get_val();
        self.inspector.push_with::<Heading, _>(move |item, _| {
            item.root
                .flex_direction(flex_row())
                .align_items(align_center())
                .gap(px(12.))
                .height(px(32.))
                .pad_top(px(5.))
                .flex_shrink(0.);
            item.text
                .text(title.to_owned())
                .family(FONT_FAMILY)
                .font_size(13.)
                .line_height(18.)
                .weight(gfx_ui::text::TextWeight::MEDIUM)
                .color(t.foreground);
            item.line.height(px(1.)).flex_grow(1.).color(t.border);
            Ok(())
        })?;
        Ok(())
    }
    pub(super) fn pair(
        &self,
        title: &'static str,
        path: &'static str,
        names: [&'static str; 2],
        values: [f32; 2],
    ) -> Result<()> {
        let p = self.clone();
        self.inspector.push_with::<Pair, _>(move |item, ctx| {
            row(&mut item.root, &mut item.label, title, &p, 82.);
            item.root.gap(px(7.));
            for (i, (name, input)) in [(&mut item.x, &mut item.a), (&mut item.y, &mut item.b)]
                .into_iter()
                .enumerate()
            {
                let id = format!("{title} {}", names[i]);
                name.text(names[i].to_owned())
                    .family(FONT_FAMILY)
                    .font_size(11.)
                    .line_height(16.)
                    .color(p.theme.tokens.get_val().muted_foreground)
                    .width(px(12.))
                    .flex_shrink(0.);
                input.configure(
                    ctx,
                    &p.theme,
                    &InputState::new(number(values[i])),
                    InputProps {
                        accessible_name: &id,
                        ..Default::default()
                    },
                    submit(&p, move |panel, text| {
                        panel.ui_write(&format!("/{path}/{i}"), parsed(text)?)
                    }),
                )?;
                compact(input);
                input
                    .width(px(0.))
                    .flex_grow(1.)
                    .min_width(px(0.))
                    .automation_id(id);
            }
            Ok(())
        })?;
        Ok(())
    }
    pub(super) fn numeric(&self, title: &str, path: &'static str, v: f32) -> Result<()> {
        self.field(title.into(), number(v), move |panel, text| {
            panel.ui_write(path, parsed(text)?)
        })
    }
    pub(crate) fn flag(
        &self,
        title: String,
        flag: bool,
        apply: impl Fn(&Panel, bool) -> Result<()> + 'static,
    ) -> Result<()> {
        let p = self.clone();
        self.inspector.push_with::<Flag, _>(move |item, ctx| {
            row(&mut item.root, &mut item.text, &title, &p, 100.);
            item.text.flex_grow(1.);
            let owner = p.clone();
            item.toggle.configure(
                ctx,
                &p.theme,
                &CheckableState::new(flag),
                SwitchProps {
                    accessible_name: &title,
                    ..Default::default()
                },
                CheckableEvents::new(move |value, _| {
                    apply(&owner, value)?;
                    Ok(ChangeDecision::Accept)
                }),
            )?;
            item.toggle
                .automation_id(format!("{title}    {}", if flag { "On" } else { "Off" }));
            Ok(())
        })?;
        Ok(())
    }
    pub(super) fn flags(&self, visible: bool, enabled: bool) -> Result<()> {
        let p = self.clone();
        self.inspector.push_with::<Flags, _>(move |item, ctx| {
            item.root
                .flex_direction(flex_row())
                .height(px(FIELD_HEIGHT))
                .align_items(align_center())
                .gap(px(8.))
                .flex_shrink(0.);
            item.enabled.margin_left(px(20.));
            for (title, path, current, label, switch) in [
                (
                    "Visible",
                    "/visible",
                    visible,
                    &mut item.visible,
                    &mut item.show,
                ),
                (
                    "Enabled",
                    "/enabled",
                    enabled,
                    &mut item.enabled,
                    &mut item.enable,
                ),
            ] {
                label
                    .text(title.to_owned())
                    .family(FONT_FAMILY)
                    .font_size(12.)
                    .line_height(18.)
                    .color(p.theme.tokens.get_val().muted_foreground)
                    .width(px(0.))
                    .flex_grow(1.);
                let owner = p.clone();
                switch.configure(
                    ctx,
                    &p.theme,
                    &CheckableState::new(current),
                    SwitchProps {
                        accessible_name: title,
                        ..Default::default()
                    },
                    CheckableEvents::new(move |value, _| {
                        owner.ui_write(path, Value::Bool(value))?;
                        Ok(ChangeDecision::Accept)
                    }),
                )?;
                switch.automation_id(title);
            }
            Ok(())
        })?;
        Ok(())
    }
    pub(crate) fn choice(
        &self,
        title: &'static str,
        current: &str,
        options: Vec<(String, String)>,
        select: impl Fn(&Panel, &str) -> Result<()> + 'static,
    ) -> Result<()> {
        let p = self.clone();
        let current = current.to_owned();
        self.inspector.push_with::<Choice, _>(move |item, ctx| {
            let width = if p.component.get() == Some(tileink_runtime::editor::ui::path()) {
                86.
            } else {
                100.
            };
            row(&mut item.root, &mut item.label, title, &p, width);
            let cb = p.clone();
            let labels = options.clone();
            let state = SelectState::single_with(Some(current), move |key: &String| {
                labels
                    .iter()
                    .find(|(id, _)| key == id)
                    .map_or_else(|| key.clone(), |(_, s)| s.clone())
            });
            item.select.configure(
                ctx,
                &state,
                SelectEvents {
                    on_value_change: Some(Rc::new(move |v, _| {
                        if let SelectSelection::Single(Some(key)) = v {
                            select(&cb, key)?;
                        }
                        Ok(())
                    })),
                    ..Default::default()
                },
            )?;
            let theme = p.theme.clone();
            item.select.set_content::<DynChildren, _>(
                ctx,
                &p.theme,
                SelectContentProps {
                    align_item_with_trigger: false,
                    ..Default::default()
                },
                move |content, _, context| {
                    // Select computes placement from its trigger. Forcing a minimum
                    // wider than a narrow Inspector prevents the layout from settling.
                    content.popup_mut().shadows(crate::dock::elevation());
                    let body = content.body_mut();
                    body.flex_direction(flex_column());
                    for (key, name) in options.iter().cloned() {
                        let context = context.clone();
                        let t = theme.clone();
                        body.handle()
                            .push_with::<SelectItem<String>, _>(move |option, ctx| {
                                option.configure(
                                    ctx,
                                    &t,
                                    &context,
                                    SelectItemProps::new(key, &name),
                                )?;
                                option
                                    .label_mut()
                                    .font_size(FIELD_FONT)
                                    .line_height(FIELD_LINE);
                                option.automation_id(format!("{title} · {name}"));
                                Ok(())
                            })
                            .map_err(anyhow::Error::from)?;
                    }
                    Ok(())
                },
            )?;
            let context = item.select.context();
            item.trigger.configure(
                ctx,
                &p.theme,
                &context,
                SelectTriggerProps {
                    size: SelectSize::Sm,
                    accessible_name: Some(title),
                    ..Default::default()
                },
            )?;
            item.trigger
                .width(px(0.))
                .height(px(FIELD_HEIGHT))
                .flex_grow(1.)
                .automation_id(title);
            let surface = item.trigger.surface_mut();
            surface.pad_left(px(8.)).pad_top(px(3.)).pad_bottom(px(3.));
            ctx.provide_default_text_style(
                surface.id(),
                gfx_ui::text::TextStyle {
                    font_size: Some(FIELD_FONT),
                    line_height: Some(FIELD_LINE.into()),
                    ..Default::default()
                },
            )?;
            item.trigger
                .content_mut()
                .configure(ctx, &context, "Choose…")?;
            Ok(())
        })?;
        Ok(())
    }
    pub(super) fn ui_page(&self, page: Page) -> Result<()> {
        self.interface.set(page);
        self.scroll.scroll_to(0., 0.)?;
        self.inspect()
    }
}
