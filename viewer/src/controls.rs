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
    input::{Input, InputProps, InputState},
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
    value: Input,
}
fn numeric(text: &str, min: f32, max: f32) -> Result<f32> {
    let value = text.trim().parse::<f32>()?;
    anyhow::ensure!(
        value.is_finite() && (min..=max).contains(&value),
        "expected {min} to {max}"
    );
    Ok(value)
}
fn slider_caption(value: f32, decimals: u8) -> String {
    let half_unit = 0.5 * 10_f32.powi(-i32::from(decimals));
    let value = if value.abs() < half_unit { 0. } else { value };
    format!("{value:.precision$}", precision = usize::from(decimals))
}
#[test]
fn precise_entry_validates_the_authored_range() {
    assert_eq!(numeric(" -0.125 ", -1., 1.).unwrap(), -0.125);
    assert_eq!(slider_caption(-0.0001, 2), "0.00");
    let percent = numeric("3.125", 0.01, 100.).unwrap();
    assert_eq!(slider_caption(percent, 3), "3.125");
    assert_eq!(percent / 100., 0.03125);
    for input in ["NaN", "-inf", "2.", "0x01", ""] {
        assert!(numeric(input, -1., 1.).is_err());
    }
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
                    | "Profiler"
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
        self.slider_with_precision(name, v, range, 2, apply)
    }

    pub fn slider_with_precision(
        &self,
        name: &'static str,
        v: f32,
        range: [f32; 2],
        decimals: u8,
        apply: impl Fn(&mut Studio, f32) + 'static,
    ) -> Result<()> {
        let [min, max] = range;
        let caption = move |value: f32| slider_caption(value, decimals);
        let input = InputState::new(caption(v));
        let label = input.value.clone();
        let apply = Rc::new(apply);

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
            let slider = &mut item.track;
            // Scalar defaults to two coincident thumbs in this shadcn release.
            // A one-value array requests exactly one physical hit target.
            let state = SliderState::new(SliderValue::Array(vec![f64::from(
                100. * (v - min) / (max - min),
            )]));
            let typed = apply.clone();
            let thumb = state.clone();
            let invalid = input.invalid.clone();
            item.value.configure(
                ctx,
                &this.theme,
                &input,
                InputProps {
                    accessible_name: name,
                    ..Default::default()
                },
                crate::properties::submit(&this, move |p, text| {
                    let parsed = numeric(text, min, max);
                    invalid.set(parsed.is_err());
                    let value = parsed?;
                    p.change(Some(name), true, |s| typed(s, value));
                    thumb.set_value(SliderValue::Array(vec![f64::from(
                        100. * (value - min) / (max - min),
                    )]));
                    if name == "Resolution" {
                        p.view_bars()?;
                    }
                    Ok(())
                }),
            )?;
            crate::properties::compact(&mut item.value);
            item.value
                .width(px(64.))
                .min_width(px(0.))
                .flex_shrink(0.)
                .automation_id(format!("{name} readout"));
            item.value.semantics_handle().set_name(&label);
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
                        input.invalid.set(false);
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
