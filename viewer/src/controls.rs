use super::panel::Panel;
use anyhow::Result;
use gfx_ui::{
    build::Widget,
    elements::{DynChildrenHandle, Text},
    layout::StyleExt,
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
use tileink_viewer::studio::Studio;

impl Panel {
    pub fn button(
        &self,
        target: &DynChildrenHandle,
        label: impl Into<String>,
        active: bool,
        click: impl Fn(&Panel) -> Result<()> + 'static,
    ) -> Result<()> {
        let label = label.into();
        let this = self.clone();
        target.push_with::<Button, _>(move |btn, ctx| {
            let cb = this.clone();
            btn.configure(
                ctx,
                &this.theme,
                ButtonProps {
                    label: &label,
                    size: ButtonSize::Sm,
                    variant: if active {
                        ButtonVariant::Secondary
                    } else {
                        ButtonVariant::Ghost
                    },
                    ..Default::default()
                },
                ButtonEvents::new(move |_| click(&cb)),
            )?;
            btn.automation_id(label);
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
        // Transform drags supply rigid motion. Material and lighting edits
        // invalidate the radiance history even if geometry did not move.
        let transform = self.tab.get() == 1;
        let [min, max] = range;
        let label = State::new(format!("{name}     {v:.2}"));
        self.caption(&self.inspector, label.clone())?;
        let this = self.clone();
        self.inspector.push_with::<Slider, _>(move |slider, ctx| {
            let state = SliderState::new(SliderValue::Scalar(f64::from(
                100. * (v - min) / (max - min),
            )));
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
                        if let SliderValue::Scalar(n) = event.value {
                            let value = min + n as f32 * (max - min) / 100.;
                            label.set(format!("{name}     {value:.2}"));
                            if transform {
                                this.navigate(|s| apply(s, value));
                            } else {
                                this.edit(|s| apply(s, value));
                            }
                        }
                        Ok(ChangeDecision::Accept)
                    })),
                    ..Default::default()
                },
            )?;
            slider.width(pct(100.)).height(px(20.)).automation_id(name);
            Ok(())
        })?;
        Ok(())
    }
}
