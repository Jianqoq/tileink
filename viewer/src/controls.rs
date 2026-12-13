use super::panel::Panel;
use anyhow::Result;
use gfx_ui::{
    build::Widget,
    elements::{DynChildrenHandle, Rect, Text},
    layout::StyleExt,
    macros::component,
    prelude::*,
    var::State,
};
use gfx_ui_shadcn::{
    button::{Button, ButtonEvents, ButtonProps, ButtonSize, ButtonVariant},
    checkable::ChangeDecision,
    slider::{Slider, SliderEvents, SliderProps, SliderState, SliderValue},
    theme::FONT_FAMILY,
};
use std::rc::Rc;
use tileink_runtime::studio::Studio;

#[component(hierarchy:row {name track value})]
struct Scalar {
    #[child]
    row: Rect,
    #[child]
    name: Text,
    #[child]
    track: Slider,
    #[child]
    value: Text,
}
impl Panel {
    pub fn button(
        &self,
        target: &DynChildrenHandle,
        label: impl Into<String>,
        active: bool,
        click: impl Fn(&Panel) -> Result<()> + 'static,
    ) -> Result<()> {
        let label = label.into();
        self.named_button(target, label.clone(), label, active, click)
    }
    pub fn named_button(
        &self,
        target: &DynChildrenHandle,
        id: String,
        label: String,
        active: bool,
        click: impl Fn(&Panel) -> Result<()> + 'static,
    ) -> Result<()> {
        let this = self.clone();
        target.push_with::<Button, _>(move |btn, ctx| {
            let cb = this.clone();
            let icon = crate::chrome::symbol(&label);
            let compact = matches!(
                label.as_str(),
                "Frame all"
                    | "Focus"
                    | "Grid"
                    | "Undo"
                    | "Redo"
                    | "Split view"
                    | "Set game camera"
                    | "Auto frame game"
            );
            btn.configure(
                ctx,
                &this.theme,
                ButtonProps {
                    label: if compact { "" } else { &label },
                    accessible_name: Some(&label),
                    leading_icon: icon.as_deref(),
                    size: if compact {
                        ButtonSize::IconSm
                    } else {
                        ButtonSize::Sm
                    },
                    variant: if active {
                        ButtonVariant::Secondary
                    } else {
                        ButtonVariant::Ghost
                    },
                    ..Default::default()
                },
                ButtonEvents::new(move |_| click(&cb)),
            )?;
            btn.automation_id(id);
            Ok(())
        })?;
        Ok(())
    }
    pub fn section(&self, name: &str) -> Result<()> {
        let label = name.to_owned();
        let fg = self.theme.tokens.get_val().foreground;
        self.inspector.push_with::<Text, _>(move |t, _| {
            t.text(label)
                .color(fg)
                .weight(gfx_ui::text::TextWeight::MEDIUM)
                .font_size(13.)
                .family(FONT_FAMILY)
                .line_height(30.);
            Ok(())
        })?;
        Ok(())
    }
    pub fn tree_item(
        &self,
        index: usize,
        label: String,
        shown: bool,
        active: bool,
        depth: usize,
    ) -> Result<()> {
        let panel = self.clone();
        self.tree.push_with::<Button, _>(move |btn, ctx| {
            let on = panel.clone();
            let symbol = if shown {
                crate::chrome::icon(crate::chrome::CUBE)
            } else {
                crate::chrome::symbol("Show selected").unwrap()
            };
            btn.configure(
                ctx,
                &panel.theme,
                ButtonProps {
                    label: &label,
                    leading_icon: Some(&symbol),
                    size: ButtonSize::Sm,
                    variant: if active {
                        ButtonVariant::Secondary
                    } else {
                        ButtonVariant::Ghost
                    },
                    ..Default::default()
                },
                ButtonEvents::new(move |e| {
                    let mods =
                        if let gfx_ui::interaction::component_event::ActivationSource::Pointer {
                            modifiers,
                            ..
                        } = e.event.source
                        {
                            modifiers
                        } else {
                            Default::default()
                        };
                    on.choose(index, mods)
                }),
            )?;
            panel
                .tree_rows
                .borrow_mut()
                .push((btn.root.id(), Some(index)));
            let drag = panel.clone();
            btn.root.on_drag_ended(ctx, move |e| {
                if e.event.cancelled || !drag.transport.editing.get_val() {
                    return Ok(());
                }
                let rows = drag.tree_rows.borrow().clone();
                for (target, parent) in rows {
                    if parent == Some(index) {
                        continue;
                    }
                    let Some((x, y)) = e.global_pos(target) else {
                        continue;
                    };
                    let (w, h) = e.size(target)?;
                    if (x..x + w).contains(&e.event.x) && (y..y + h).contains(&e.event.y) {
                        let result = drag.studio.borrow_mut().reparent(index, parent);
                        if let Err(err) = result {
                            drag.status.set(err.to_string());
                            return Ok(());
                        }
                        return drag.rebuild();
                    }
                }
                Ok(())
            });
            btn.surface
                .justify_content(justify_flex_start())
                .pad_left(px(10. + 12. * depth.min(4) as f32));
            btn.height(px(if panel.settings.values.get().compact {
                24.
            } else {
                30.
            }))
            .automation_id(label);
            Ok(())
        })?;
        Ok(())
    }
    pub fn caption(&self, target: &DynChildrenHandle, text: State<String>) -> Result<()> {
        let color = self.theme.tokens.get_val().muted_foreground;
        target.push_with::<Text, _>(move |label, _| {
            label
                .text(&text)
                .font_size(12.)
                .line_height(17.)
                .color(color)
                .family(FONT_FAMILY);
            Ok(())
        })?;
        Ok(())
    }
    pub fn slider(
        &self,
        name: &'static str,
        v: f32,
        range: [f32; 2],
        apply: impl Fn(&mut Studio, f32) + 'static,
    ) -> Result<()> {
        // Material and lighting edits invalidate the radiance history.
        let [min, max] = range;
        let caption = move |value: f32| {
            let value = if value.abs() < 0.005 { 0. } else { value };
            format!("{value:.2}")
        };
        let label = State::new(caption(v));

        let this = self.clone();
        self.inspector.push_with::<Scalar, _>(move |item, ctx| {
            let t = this.theme.tokens.get_val();
            item.row
                .flex_direction(flex_row())
                .align_items(align_center())
                .height(px(30.))
                .gap(px(12.))
                .flex_shrink(0.);
            item.name
                .text(name.to_owned())
                .width(px(92.))
                .flex_shrink(0.)
                .font_size(12.)
                .line_height(17.)
                .color(t.muted_foreground)
                .family(FONT_FAMILY);
            item.value
                .automation_id(format!("{name} readout"))
                .text(&label)
                .width(px(39.))
                .flex_shrink(0.)
                .font_size(12.)
                .line_height(17.)
                .color(t.foreground)
                .family(FONT_FAMILY);
            item.value.semantics_handle().set_name(&label);
            let slider = &mut item.track;
            // Scalar defaults to two coincident thumbs in this shadcn release.
            // A one-value array requests exactly one physical hit target.
            let state = SliderState::new(SliderValue::Array(vec![f64::from(
                100. * (v - min) / (max - min),
            )]));
            let theme = this.theme.clone();
            slider.configure(
                ctx,
                &theme,
                &state,
                SliderProps {
                    accessible_name: name,
                },
                SliderEvents {
                    on_value_change: Some(Rc::new(move |event| {
                        // The keyboard preserves the initial array. A pointer
                        // gesture proposes a scalar for one thumb.
                        let n = match &event.value {
                            SliderValue::Scalar(n) => *n,
                            SliderValue::Array(values) if values.len() == 1 => values[0],
                            _ => return Ok(ChangeDecision::Cancel),
                        };
                        let value = min + n as f32 * (max - min) / 100.;
                        label.set(caption(value));
                        this.change(Some(name), true, |s| apply(s, value));
                        if name == "Resolution" {
                            this.view_bars()?;
                        }
                        Ok(ChangeDecision::Accept)
                    })),
                    ..Default::default()
                },
            )?;
            // The shadcn track is four pixels high inside a block. Size the
            // actual hit target too, keeping the visible rail centered on its label.
            slider.control_mut().height(px(20.));
            slider
                .width(px(0.))
                .flex_grow(1.)
                .height(px(20.))
                .automation_id(name);
            Ok(())
        })?;
        Ok(())
    }
}
