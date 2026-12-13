//! Workspace preferences. Search only rebuilds the matching navigation and
//! rows, so it never unmounts the focused native text field.
mod rows;
use crate::{commands::Action, panel::Panel, preferences::Preferences};
use anyhow::Result;
use gfx_ui::{
    build::{BuildContext, Widget},
    elements::{DynChildren, DynChildrenHandle, Rect, Text},
    layout::StyleExt,
    macros::component,
    prelude::*,
    var::{State, StateCell},
};
use gfx_ui_shadcn::{
    button::{Button, ButtonEvents, ButtonProps, ButtonSize, ButtonVariant},
    input::{Input, InputEvents, InputProps, InputState},
    theme::FONT_FAMILY,
};
use std::cell::{Cell, RefCell};

#[component(hierarchy:page {side {label search nav} main {body {title description group {rows}} line actions {feedback cancel save}}})]
pub struct SettingsPage {
    #[child]
    page: Rect,
    #[child]
    side: Rect,
    #[child]
    label: Text,
    #[child]
    search: Input,
    #[child]
    nav: DynChildren,
    #[child]
    main: Rect,
    #[child]
    title: Text,
    #[child]
    description: Text,
    #[child]
    group: Rect,
    #[child]
    rows: DynChildren,
    #[child]
    body: Rect,
    #[child]
    line: Rect,
    #[child]
    actions: Rect,
    #[child]
    feedback: Text,
    #[child]
    cancel: Button,
    #[child]
    save: Button,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Appearance,
    Viewport,
    Playback,
    Shortcuts,
}
impl Page {
    const ALL: [Self; 4] = [
        Self::Appearance,
        Self::Viewport,
        Self::Playback,
        Self::Shortcuts,
    ];
    fn title(self) -> &'static str {
        match self {
            Self::Appearance => "Appearance",
            Self::Viewport => "Viewport",
            Self::Playback => "Playback",
            Self::Shortcuts => "Shortcuts",
        }
    }
    fn description(self) -> &'static str {
        match self {
            Self::Appearance => "Choose the colors and information you see in the editor.",
            Self::Viewport => "Adjust scene guides and camera navigation.",
            Self::Playback => "Choose how often the game preview redraws.",
            Self::Shortcuts => {
                if cfg!(target_os = "macos") {
                    "Select a shortcut and press ⌘ with a letter. Shift is optional."
                } else {
                    "Select a shortcut and press Ctrl with a letter. Shift is optional."
                }
            }
        }
    }
}
pub struct Settings {
    pub open: StateCell<bool>,
    pub workspace: StateCell<bool>,
    pub values: Cell<Preferences>,
    draft: Cell<Preferences>,
    unchanged: StateCell<bool>,
    pub bindings: [State<String>; 6],
    search: RefCell<String>,
    current: Cell<Page>,
    title: State<String>,
    description: State<String>,
    feedback: State<String>,
    nav: DynChildrenHandle,
    rows: DynChildrenHandle,
}
impl Settings {
    pub fn new(widget: &SettingsPage) -> Self {
        let values = Preferences::path()
            .and_then(|path| Preferences::load(&path).ok())
            .unwrap_or_default();
        Self {
            open: StateCell::new(false),
            workspace: StateCell::new(true),
            values: Cell::new(values),
            draft: Cell::new(values),
            unchanged: StateCell::new(true),
            bindings: values.keys.map(|k| State::new(k.label())),
            search: RefCell::default(),
            current: Cell::new(Page::Appearance),
            title: State::default(),
            description: State::default(),
            feedback: State::default(),
            nav: widget.nav.handle(),
            rows: widget.rows.handle(),
        }
    }
    fn stage(&self, next: Preferences) {
        self.draft.set(next);
        self.unchanged.set(next == self.values.get());
        self.feedback.set(String::new());
    }
    fn save(&self, mut keymap: gfx_ui::command::Keymap<'_>) -> Result<()> {
        let next = self.draft.get();
        if next == self.values.get() {
            return Ok(());
        }
        next.validate()?;
        let old = keymap.profile();
        let mut profile = old.clone();
        for action in Action::ALL {
            profile.set(action.id(), [next.keys[action as usize].shortcut()])?;
        }
        keymap.apply_profile(&profile)?;
        // Do not leave a new keymap active after a failed file transaction.
        if let Some(path) = Preferences::path()
            && let Err(error) = next.save(&path)
        {
            keymap.apply_profile(&old)?;
            return Err(error);
        }
        for (state, key) in self.bindings.iter().zip(next.keys) {
            state.set(key.label());
        }
        self.values.set(next);
        self.stage(next);
        Ok(())
    }
    fn matches(&self, page: Page, text: &str) -> bool {
        let key = self.search.borrow();
        page.title().to_lowercase().contains(key.as_str())
            || text.to_lowercase().contains(key.as_str())
    }
    fn contains(&self, page: Page) -> bool {
        if page == Page::Shortcuts {
            Action::ALL.iter().any(|&a| self.shortcut_matches(a))
        } else {
            rows::OPTIONS
                .iter()
                .any(|s| s.page == page && self.matches(page, s.name))
        }
    }
    fn shortcut_matches(&self, a: Action) -> bool {
        self.matches(
            Page::Shortcuts,
            &format!(
                "{} {}",
                a.label(),
                self.draft.get().keys[a as usize].label()
            ),
        )
    }
}
impl SettingsPage {
    pub fn configure(self: &mut Box<Self>, ctx: &mut BuildContext, p: &Panel) -> Result<()> {
        let t = p.theme.tokens.get_val();
        let s = &p.settings;
        self.page
            .visible(&s.open)
            .flex_direction(flex_row())
            .flex_grow(1.)
            .min_height(px(0.))
            .gap(px(1.))
            .color(t.border)
            .automation_id("settings-page");
        self.side
            .flex_direction(flex_column())
            .width(px(270.))
            .pad(px(18.))
            .gap(px(14.))
            .color(t.background);
        self.main
            .flex_direction(flex_column())
            .flex_grow(1.)
            .min_width(px(0.))
            .automation_id("settings-content")
            .color(t.card);
        self.body
            .flex_direction(flex_column())
            .flex_grow(1.)
            .min_height(px(0.))
            .pad(px(42.))
            .pad_bottom(px(10.))
            .gap(px(10.));
        self.label
            .text("Settings".to_string())
            .font_size(21.)
            .line_height(36.)
            .family(FONT_FAMILY)
            .weight(gfx_ui::text::TextWeight::MEDIUM)
            .color(t.foreground);
        let owner = p.clone();
        self.search.configure(
            ctx,
            &p.theme,
            &InputState::new(""),
            InputProps {
                accessible_name: "Search settings",
                placeholder: "Search settings…",
            },
            InputEvents::new(move |change| {
                owner.settings.feedback.set(String::new());
                owner
                    .settings
                    .search
                    .replace(change.value.trim().to_lowercase());
                owner.settings_page()
            }),
        )?;
        self.search.automation_id("Search settings");
        self.nav
            .flex_direction(flex_column())
            .flex_grow(1.)
            .gap(px(4.));
        self.line
            .width(pct(100.))
            .height(px(1.))
            .flex_shrink(0.)
            .color(t.border)
            .automation_id("settings-divider");
        self.actions
            .flex_direction(flex_row())
            .align_items(align_center())
            .gap(px(10.))
            .pad(px(42.))
            .pad_top(px(18.))
            .flex_shrink(0.);
        self.feedback.flex_grow(1.).min_width(px(0.));
        let cancel = p.clone();
        self.cancel.configure(
            ctx,
            &p.theme,
            ButtonProps {
                label: "Cancel",
                variant: ButtonVariant::Ghost,
                ..Default::default()
            },
            ButtonEvents::new(move |_| cancel.toggle_settings()),
        )?;
        self.cancel.automation_id("Cancel settings").width(px(86.));
        let owner = p.clone();
        self.save.configure(
            ctx,
            &p.theme,
            ButtonProps {
                label: "Save",
                disabled: Some(&s.unchanged),
                ..Default::default()
            },
            ButtonEvents::new(move |e| {
                if let Err(error) = owner.settings.save(e.keymap()) {
                    owner
                        .settings
                        .feedback
                        .set(format!("Could not save settings · {error}"));
                }
                Ok(())
            }),
        )?;
        self.save.automation_id("Save settings").width(px(88.));
        self.title
            .text(&s.title)
            .font_size(24.)
            .line_height(33.)
            .family(FONT_FAMILY)
            .weight(gfx_ui::text::TextWeight::MEDIUM)
            .color(t.foreground);
        for (label, state) in [
            (&mut self.description, &s.description),
            (&mut self.feedback, &s.feedback),
        ] {
            label
                .text(state)
                .family(FONT_FAMILY)
                .font_size(13.)
                .line_height(19.)
                .color(t.muted_foreground);
        }
        self.group
            .flex_direction(flex_column())
            .margin_top(px(15.))
            .max_width(px(850.))
            .color(t.border);
        self.rows.flex_direction(flex_column()).gap(px(1.));
        Ok(())
    }
}
impl Panel {
    pub fn toggle_settings(&self) -> Result<()> {
        let s = &self.settings;
        if self.gesture.get().is_some() {
            return Ok(());
        }
        let opening = !s.open.get_val();
        if opening && self.transport.game.borrow_mut().pause() {
            self.refresh_transport()?;
        }
        s.stage(s.values.get());
        crate::chrome::accent(&self.theme, s.values.get().accent);
        s.open.set(opening);
        s.workspace.set(!opening);
        if !opening {
            self.try_compile()?;
        }
        if opening {
            s.feedback.set(String::new());
            self.settings_page()
        } else {
            if self.transport.editing.get_val() {
                self.rebuild()?;
            }
            self.refresh_transport()
        }
    }
    fn settings_page(&self) -> Result<()> {
        let s = &self.settings;
        let pages = Page::ALL
            .into_iter()
            .filter(|&page| s.contains(page))
            .collect::<Vec<_>>();
        s.nav.clear()?;
        s.rows.clear()?;
        if pages.is_empty() {
            s.title.set("No matching settings".into());
            s.description
                .set("Try another setting or shortcut name.".into());
            return Ok(());
        }
        if !pages.contains(&s.current.get()) {
            s.current.set(pages[0]);
        }
        let active = s.current.get();
        for page in pages {
            let panel = self.clone();
            s.nav.push_with::<Button, _>(move |btn, ctx| {
                let name = page.title();
                let icon = crate::chrome::symbol(name);
                let cb = panel.clone();
                btn.configure(
                    ctx,
                    &panel.theme,
                    ButtonProps {
                        label: name,
                        leading_icon: icon.as_deref(),
                        size: ButtonSize::Sm,
                        variant: if active == page {
                            ButtonVariant::Secondary
                        } else {
                            ButtonVariant::Ghost
                        },
                        ..Default::default()
                    },
                    ButtonEvents::new(move |_| {
                        cb.settings.current.set(page);
                        cb.settings.feedback.set(String::new());
                        cb.settings_page()
                    }),
                )?;
                btn.surface
                    .justify_content(justify_flex_start())
                    .pad_left(px(12.));
                btn.height(px(35.)).automation_id(name);
                Ok(())
            })?;
        }
        s.title.set(active.title().into());
        s.description.set(active.description().into());
        self.settings_rows(active)
    }
}
