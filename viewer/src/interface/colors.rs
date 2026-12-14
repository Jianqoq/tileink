//! Edit a local RGBA draft. A cancelled picker leaves history and the game
//! World alone. Apply commits one component change, including the alpha byte.
use super::Panel;
use anyhow::Result;
use gfx_ui::var::StateCell;
use gfx_ui::{
    Color,
    build::Widget,
    elements::{Rect, Text},
    layout::StyleExt,
    macros::component,
    prelude::*,
    props::BorderRadius,
};
use gfx_ui_shadcn::popover::{
    Popover, PopoverActionEvents, PopoverContext, PopoverEvents, PopoverProps, PopoverState,
    PopoverTrigger, PopoverTriggerProps, Position, Side,
};
use gfx_ui_shadcn::{
    button::{Button, ButtonEvents, ButtonProps, ButtonSize, ButtonVariant},
    color_picker::{
        ColorPicker, ColorPickerEvents, ColorPickerProps, ColorPickerState, ColorPickerSubscription,
    },
};
use serde_json::json;
use std::rc::Rc;

#[derive(Default, Clone, Copy, Debug, PartialEq)]
pub(crate) enum Ink {
    #[default]
    Text,
    Fill,
    Accent,
    Base(usize),
    Constant(usize, usize),
    Light,
    Particle,
}
impl Ink {
    fn label(self) -> &'static str {
        match self {
            Self::Text => "Text color",
            Self::Fill => "Background",
            Self::Accent => "Accent",
            Self::Base(_) => "Base color",
            Self::Constant(..) => "Node color",
            Self::Particle => "Particle color",
            Self::Light => "Light color",
        }
    }
}

#[component(hierarchy:root {label button chip popup})]
struct Swatch {
    #[child]
    root: Rect,
    #[child]
    label: Text,
    #[child]
    button: PopoverTrigger<Button>,
    #[child]
    chip: Rect,
    #[child]
    popup: Popover,
}
#[component(hierarchy:root {title picker notice actions {cancel apply}})]
struct Edit {
    #[default(None)]
    watch: Option<ColorPickerSubscription>,
    #[child]
    root: Rect,
    #[child]
    title: Text,
    #[child]
    picker: ColorPicker,
    #[child]
    notice: Text,
    #[child]
    actions: Rect,
    #[child]
    cancel: Button,
    #[child]
    apply: Button,
}
pub(crate) fn swatch_bytes([r, g, b, a]: [f32; 4]) -> [u8; 4] {
    let [r, g, b] = [r, g, b].map(|v| {
        let s = if v <= 0.0031308 {
            12.92 * v
        } else {
            1.055 * v.powf(1. / 2.4) - 0.055
        };
        (s * 255.).round() as u8
    });
    [r, g, b, (a * 255.).round() as u8]
}
fn scene_color(input: [u8; 4], prior: [f32; 4]) -> [f32; 4] {
    let before = swatch_bytes(prior);
    std::array::from_fn(|i| {
        // Preserve unedited HDR and sub-byte linear channel values exactly.
        if before[i] == input[i] {
            return prior[i];
        }
        let s = f32::from(input[i]) / 255.;
        if i == 3 {
            s
        } else if s <= 0.04045 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    })
}
pub(crate) fn light_path() -> &'static str {
    <tileink_runtime::bevy_tileink::PointEmitter as bevy_reflect::TypePath>::type_path()
}
fn rgb_notice(text: &mut Text, p: &Panel) {
    text.text("This value uses RGB only.".to_owned())
        .family(gfx_ui_shadcn::theme::FONT_FAMILY)
        .font_size(12.)
        .color(p.theme.tokens.get_val().muted_foreground);
}
fn color([r, g, b, a]: [u8; 4]) -> Color {
    Color { r, g, b, a }
}
fn describe([r, g, b, a]: [u8; 4]) -> String {
    format!(
        "#{r:02X}{g:02X}{b:02X}      {:.0}%",
        f32::from(a) * 100. / 255.
    )
}

impl Panel {
    pub(crate) fn linear_picker(&self, ink: Ink, prior: [f32; 4]) -> Result<()> {
        self.swatch(ink, swatch_bytes(prior))
    }
    fn commit_color(&self, ink: Ink, bytes: [u8; 4]) -> Result<()> {
        match ink {
            Ink::Base(mid) => {
                if self.studio.borrow().material() == Some(mid) {
                    self.edit(|s| {
                        let color = &mut s.model.materials[mid].color;
                        *color = scene_color(bytes, *color);
                    });
                }
                self.inspect()
            }
            Ink::Constant(mid, i) => self.graph_edit(mid, |g| {
                let n = g.nodes.get_mut(i).ok_or("missing node")?;
                if n.op != tileink::scene3d::pbr::graph::Op::Constant {
                    return Err("not a color node");
                }
                let [r, g, b] = n.value;
                let [r, g, b, _] = scene_color(bytes, [r, g, b, 1.]);
                n.value = [r, g, b];
                Ok(i)
            }),
            Ink::Particle => {
                let [r, g, b] = {
                    let s = self.studio.borrow();
                    let Some(e) = s
                        .scene
                        .world()
                        .get::<tileink_runtime::bevy_tileink::ParticleEmitter>(
                            s.scene.entity(s.selected),
                        )
                    else {
                        return Ok(());
                    };
                    e.color
                };
                let [r, g, b, _] = scene_color(bytes, [r, g, b, 1.]);
                self.apply_field(
                    crate::properties::particles::path(),
                    "/color",
                    json!([r, g, b]),
                )
            }
            Ink::Light => {
                let [r, g, b] = {
                    let s = self.studio.borrow();
                    let Some(light) = s
                        .scene
                        .world()
                        .get::<tileink_runtime::bevy_tileink::PointEmitter>(
                            s.scene.entity(s.selected),
                        )
                    else {
                        return Ok(());
                    };
                    light.color
                };
                let [r, g, b, _] = scene_color(bytes, [r, g, b, 1.]);
                self.apply_field(light_path(), "/color", json!([r, g, b]))
            }
            Ink::Fill => self.ui_write("/background", json!(bytes)),
            Ink::Text => self.ui_write("/foreground", json!(bytes)),
            Ink::Accent => self.ui_write("/accent", json!(bytes)),
        }
    }
    pub(super) fn swatch(&self, ink: Ink, rgba: [u8; 4]) -> Result<()> {
        let owner = self.clone();
        self.inspector.push_with::<Swatch, _>(move |item, ctx| {
            let label = ink.label();
            crate::properties::row(&mut item.root, &mut item.label, label, &owner, 86.);
            let popup = PopoverState::default();
            let state = ColorPickerState {
                active: popup.open.clone(),
                ..ColorPickerState::new(color(rgba))
            };
            let preview = StateCell::new(color(rgba));
            let chip = preview.clone();
            let p = owner.clone();
            item.popup.configure::<Edit, _>(
                ctx,
                &owner.theme,
                &popup,
                PopoverProps {
                    position: Position {
                        side: Side::Left,
                        // Clear the label column and leave room for the shadow.
                        side_offset: 114.,
                        ..Default::default()
                    },
                    ..Default::default()
                },
                PopoverEvents::default(),
                move |content, ctx, dialog| {
                    content
                        .inner
                        .popup
                        .width(px(286.))
                        .pad(px(14.))
                        .shadows(crate::dock::elevation())
                        .automation_id("Inspector color picker");
                    content
                        .body_mut()
                        .configure(ctx, &p, ink, &state, &chip, dialog)
                },
            )?;
            let arrow = crate::chrome::icon("m9 6 6 6-6 6");
            item.button.configure(
                ctx,
                &owner.theme,
                &item.popup.context(),
                PopoverTriggerProps::new(ButtonProps {
                    label: &describe(rgba),
                    variant: ButtonVariant::Outline,
                    size: ButtonSize::Sm,
                    trailing_icon: Some(&arrow),
                    accessible_name: Some(label),
                    ..Default::default()
                }),
                PopoverActionEvents::default(),
            )?;
            item.button
                .automation_id(label)
                .flex_grow(1.)
                .height(px(crate::properties::FIELD_HEIGHT));
            let control = &mut item.button.inner.root;
            control
                .label
                .font_size(crate::properties::FIELD_FONT)
                .line_height(crate::properties::FIELD_LINE);
            control
                .surface
                .pad_left(px(36.))
                .justify_content(justify_space_between());
            item.chip
                .set_pointer_events(gfx_ui::interaction::PointerEvents::None);
            item.chip
                .position(absolute())
                .inset_left(px(99.))
                .inset_top(px(5.))
                .width(px(16.))
                .height(px(16.))
                .border_radius(BorderRadius::all(4.))
                .color(&preview);
            Ok(())
        })?;
        Ok(())
    }
}
impl Edit {
    fn configure(
        &mut self,
        ctx: &mut gfx_ui::build::BuildContext,
        panel: &Panel,
        ink: Ink,
        state: &ColorPickerState,
        chip: &StateCell<Color>,
        dialog: &PopoverContext<()>,
    ) -> gfx_ui::errors::Result<()> {
        self.root.flex_direction(flex_column()).gap(px(12.));
        self.title
            .text(ink.label().to_owned())
            .family(gfx_ui_shadcn::theme::FONT_FAMILY)
            .font_size(13.)
            .line_height(18.)
            .weight(gfx_ui::text::TextWeight::MEDIUM)
            .color(panel.theme.tokens.get_val().popover_foreground);
        let drawing = chip.clone();
        self.picker.configure(
            ctx,
            &panel.theme,
            state,
            ColorPickerProps {
                accessible_name: ink.label(),
            },
            ColorPickerEvents {
                on_preview: Some(Rc::new(move |value| drawing.set(value))),
                ..Default::default()
            },
        )?;
        self.picker.root.width(pct(100.));
        crate::properties::compact(&mut self.picker.hex);
        self.picker.hex.automation_id("Color hex");
        self.picker.area.automation_id("Color area");
        self.actions
            .flex_direction(flex_row())
            .justify_content(justify_flex_end())
            .gap(px(8.));
        self.notice.visible(matches!(
            ink,
            Ink::Particle | Ink::Light | Ink::Constant(..)
        ));
        if matches!(ink, Ink::Particle | Ink::Light | Ink::Constant(..)) {
            rgb_notice(&mut self.notice, panel);
        }
        let draft = self.picker.context();
        let cancel = dialog.clone();
        self.cancel.configure(
            ctx,
            &panel.theme,
            ButtonProps {
                label: "Cancel",
                size: ButtonSize::Sm,
                variant: ButtonVariant::Ghost,
                ..Default::default()
            },
            ButtonEvents::new(move |_| {
                draft.cancel()?;
                cancel.close()?;
                Ok(())
            }),
        )?;
        self.cancel.automation_id("Cancel color");
        let p = panel.clone();
        let editor = self.picker.context();
        let close = dialog.clone();
        let disabled = StateCell::new(true);
        self.apply.configure(
            ctx,
            &panel.theme,
            ButtonProps {
                label: "Apply",
                disabled: Some(&disabled),
                size: ButtonSize::Sm,
                ..Default::default()
            },
            ButtonEvents::new(move |_| {
                let draft = editor.snapshot()?;
                if !draft.valid || !draft.dirty {
                    return Ok(());
                }
                let Color { r, g, b, a } = draft.preview;
                close.close()?;
                p.commit_color(ink, [r, g, b, a])
            }),
        )?;
        self.apply.automation_id("Apply color");
        self.watch = Some(self.picker.context().observe(move |s| {
            disabled.set_if_changed(!(s.active && s.valid && s.dirty));
        })?);
        Ok(())
    }
}

#[test]
fn swatches_keep_alpha_and_hex_order() {
    let bytes = [12, 171, 255, 128];
    assert_eq!(describe(bytes), "#0CABFF      50%");
    assert_eq!(color(bytes).a, 128);
}

#[test]
fn edited_scene_rgb_decodes_srgb_but_preserves_alpha_and_unedited_channels() {
    let linear = [0.004121, 0.13444, 3.4, 0.3125];
    let mut s = swatch_bytes(linear);
    s[0] = 128;
    let next = scene_color(s, linear);
    assert!((next[0] - 0.21586).abs() < 1e-5);
    assert_eq!(next[1..], linear[1..]);
    assert_eq!(swatch_bytes(next), s);
}
