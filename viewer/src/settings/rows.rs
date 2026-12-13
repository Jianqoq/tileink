use super::*;
use crate::preferences::Binding;
use gfx_ui::input::{Key, ModifiersState};
use gfx_ui_shadcn::{
    checkable::{ChangeDecision, CheckableEvents, CheckableState},
    switch::{Switch, SwitchProps},
};
use std::rc::Rc;

#[derive(Clone, Copy)]
enum Control {
    Toggle(fn(&mut Preferences) -> &mut bool),
    Choice(
        &'static [&'static str],
        fn(Preferences) -> usize,
        fn(&mut Preferences, usize),
    ),
}
pub(super) struct OptionRow {
    pub page: Page,
    pub name: &'static str,
    detail: &'static str,
    control: Control,
}
use Page::*;
pub(super) const OPTIONS: &[OptionRow] = &[
    OptionRow {
        page: Appearance,
        name: "Accent color",
        detail: "Highlight selected tools and controls.",
        control: Control::Choice(
            &["Teal", "Blue", "Violet"],
            |s| s.accent,
            |s, v| s.accent = v,
        ),
    },
    OptionRow {
        page: Appearance,
        name: "Compact hierarchy",
        detail: "Reduce the height of entity rows.",
        control: Control::Toggle(|s| &mut s.compact),
    },
    OptionRow {
        page: Appearance,
        name: "Performance statistics",
        detail: "Show frame rate, GPU time and memory in the status bar.",
        control: Control::Toggle(|s| &mut s.metrics),
    },
    OptionRow {
        page: Viewport,
        name: "Floor grid",
        detail: "Show the ground plane while editing.",
        control: Control::Toggle(|s| &mut s.grid),
    },
    OptionRow {
        page: Viewport,
        name: "Orientation axes",
        detail: "Show the camera orientation in the upper right.",
        control: Control::Toggle(|s| &mut s.compass),
    },
    OptionRow {
        page: Viewport,
        name: "Camera speed",
        detail: "Scale orbit and pan movement.",
        control: Control::Choice(&["0.5×", "1×", "2×"], |s| s.speed, |s, v| s.speed = v),
    },
    OptionRow {
        page: Viewport,
        name: "Invert zoom",
        detail: "Reverse the direction of the mouse wheel.",
        control: Control::Toggle(|s| &mut s.invert),
    },
    OptionRow {
        page: Playback,
        name: "Preview frame rate",
        detail: "The simulation stays fixed at 60 steps per second.",
        control: Control::Choice(
            &["30 fps", "60 fps", "120 fps"],
            |s| match s.fps {
                30 => 0,
                60 => 1,
                _ => 2,
            },
            |s, v| s.fps = [30, 60, 120][v],
        ),
    },
];
#[component(hierarchy:row {copy {name detail} controls})]
struct Row {
    #[child]
    row: Rect,
    #[child]
    copy: Rect,
    #[child]
    name: Text,
    #[child]
    detail: Text,
    #[child]
    controls: DynChildren,
}
impl Row {
    fn setup(&mut self, p: &Panel, name: &str, detail: &str) {
        let t = p.theme.tokens.get_val();
        self.row
            .flex_direction(flex_row())
            .align_items(align_center())
            .height(px(if detail.is_empty() { 56. } else { 76. }))
            .color(t.card);
        self.copy
            .flex_direction(flex_column())
            .gap(px(3.))
            .flex_grow(1.)
            .min_width(px(0.));
        self.name
            .text(name.to_owned())
            .family(FONT_FAMILY)
            .weight(gfx_ui::text::TextWeight::MEDIUM)
            .font_size(14.)
            .line_height(20.)
            .color(t.foreground);
        self.detail
            .text(detail.to_owned())
            .visible(!detail.is_empty())
            .family(FONT_FAMILY)
            .font_size(12.)
            .line_height(18.)
            .color(t.muted_foreground);
        self.controls
            .flex_direction(flex_row())
            .align_items(align_center())
            .gap(px(3.))
            .flex_shrink(0.);
    }
}
impl Panel {
    pub(super) fn settings_rows(&self, page: Page) -> Result<()> {
        let s = &self.settings;
        if page == Shortcuts {
            for action in Action::ALL.into_iter().filter(|&a| s.shortcut_matches(a)) {
                let owner = self.clone();
                s.rows.push_with::<Row, _>(move |row, _| {
                    row.setup(&owner, action.label(), "");
                    row.controls
                        .handle()
                        .push_with::<Input, _>(move |input, ctx| {
                            owner.bind_key(input, ctx, action)?;
                            Ok(())
                        })
                        .map_err(anyhow::Error::from)?;
                    Ok(())
                })?;
            }
            return Ok(());
        }
        for option in OPTIONS
            .iter()
            .filter(|o| o.page == page && s.matches(page, o.name))
        {
            let p = self.clone();
            s.rows.push_with::<Row, _>(move |row, _| {
                row.setup(&p, option.name, option.detail);
                let controls = row.controls.handle();
                match option.control {
                    Control::Toggle(field) => {
                        controls
                            .push_with::<Switch, _>(move |switch, ctx| {
                                let cb = p.clone();
                                let initial = *field(&mut p.settings.draft.get());
                                switch.configure(
                                    ctx,
                                    &p.theme,
                                    &CheckableState::new(initial),
                                    SwitchProps {
                                        accessible_name: option.name,
                                        ..Default::default()
                                    },
                                    CheckableEvents::new(move |value, _| {
                                        let mut next = cb.settings.draft.get();
                                        *field(&mut next) = value;
                                        cb.settings.stage(next);
                                        Ok(ChangeDecision::Accept)
                                    }),
                                )?;
                                switch.automation_id(option.name);
                                Ok(())
                            })
                            .map_err(anyhow::Error::from)?;
                    }
                    Control::Choice(labels, get, set) => {
                        let current = get(p.settings.draft.get());
                        for (i, label) in labels.iter().enumerate() {
                            p.button(&controls, *label, i == current, move |p| {
                                let mut next = p.settings.draft.get();
                                set(&mut next, i);
                                p.settings.stage(next);
                                crate::chrome::accent(&p.theme, next.accent);
                                p.settings_page()
                            })?;
                        }
                    }
                }
                Ok(())
            })?;
        }
        Ok(())
    }
    fn bind_key(
        &self,
        input: &mut Box<Input>,
        ctx: &mut BuildContext,
        action: Action,
    ) -> Result<()> {
        let index = action as usize;
        let p = self.clone();
        let label = action.label();
        let input_state = InputState::new(self.settings.draft.get().keys[index].label());
        let value = input_state.value.clone();
        input.configure(
            ctx,
            &self.theme,
            &input_state,
            InputProps {
                accessible_name: label,
                ..Default::default()
            },
            InputEvents {
                on_change: Some(Rc::new(|e| {
                    e.cancel();
                    Ok(())
                })),
                on_key_down: Some(Rc::new(move |_, e| {
                    if e.repeat || e.composing {
                        return Ok(false);
                    }
                    let Key::Character(key) = e.key else {
                        return Ok(false);
                    };
                    let primary = if cfg!(target_os = "macos") {
                        ModifiersState::SUPER
                    } else {
                        ModifiersState::CONTROL
                    };
                    let shift = e.modifiers.contains(ModifiersState::SHIFT);
                    let required = if shift {
                        primary | ModifiersState::SHIFT
                    } else {
                        primary
                    };
                    if e.modifiers != required
                        || key.len() != 1
                        || !key.as_bytes()[0].is_ascii_alphabetic()
                    {
                        p.settings.feedback.set(Shortcuts.description().to_owned());
                        return Ok(true);
                    }
                    let binding = Binding {
                        key: (key.as_bytes()[0] as char).to_ascii_lowercase(),
                        shift,
                    };
                    let mut next = p.settings.draft.get();
                    next.keys[index] = binding;
                    if let Err(error) = next.validate() {
                        p.settings.feedback.set(error.to_string());
                        return Ok(true);
                    }
                    p.settings.stage(next);
                    value.set(binding.label());
                    Ok(true)
                })),
                ..Default::default()
            },
        )?;
        input
            .width(px(150.))
            .automation_id(format!("Shortcut {action:?}"));
        Ok(())
    }
}
