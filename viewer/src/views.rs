//! Each canvas owns its camera controls, output extent and temporal history.
//! Only Game drives the clock in split mode, so two paints never tick twice.
use crate::panel::Panel;
use anyhow::Result;
use gfx_ui::{
    build::Widget,
    elements::{CanvasScene, DynChildrenHandle, Text},
    var::{State, StateCell},
};
use std::cell::Cell;
use tileink_runtime::{
    camera::Orbit,
    studio::{Filter, Settings},
};

pub struct Views {
    pub scene_visible: StateCell<bool>,
    pub game_visible: StateCell<bool>,
    pub split: StateCell<bool>,
    pub game: State<CanvasScene>,
    pub saved: Cell<Option<(Orbit, Settings)>>,
    edit_split: Cell<bool>,
    play_split: Cell<bool>,
    scene_bar: DynChildrenHandle,
    game_bar: DynChildrenHandle,
}
impl Views {
    pub fn new(scene_bar: DynChildrenHandle, game_bar: DynChildrenHandle) -> Self {
        Self {
            scene_visible: StateCell::new(true),
            game_visible: StateCell::new(false),
            split: StateCell::new(false),
            game: State::new(CanvasScene::default()),
            saved: Cell::default(),
            edit_split: Cell::new(false),
            play_split: Cell::new(true),
            scene_bar,
            game_bar,
        }
    }
    pub fn toggle(&self, edit: bool) {
        let cell = if edit {
            &self.edit_split
        } else {
            &self.play_split
        };
        cell.set(!cell.get());
    }
}
impl Panel {
    pub fn game_output(&self) -> Settings {
        self.transport
            .game
            .borrow()
            .settings()
            .unwrap_or_else(|| self.studio.borrow().game_settings())
    }
    pub fn layout_views(&self) -> Result<()> {
        let v = &self.views;
        let edit = self.transport.editing.get_val();
        let split = if edit {
            v.edit_split.get()
        } else {
            v.play_split.get()
        };
        v.split.set(split);
        v.scene_visible.set(edit || split);
        v.game_visible.set(!edit || split);
        {
            let mut s = self.studio.borrow_mut();
            if !edit || !split {
                s.close_preview();
            }
            if edit && let Some((camera, settings)) = v.saved.take() {
                s.camera = camera;
                s.settings = settings;
            }
        }
        self.view_bars()
    }
    pub fn view_bars(&self) -> Result<()> {
        if !self.views.split.get_val() {
            return Ok(());
        }
        let edit = self.transport.editing.get_val();
        for (name, bar, game, output) in [
            (
                "Scene",
                &self.views.scene_bar,
                false,
                self.studio.borrow().settings,
            ),
            ("Game", &self.views.game_bar, true, self.game_output()),
        ] {
            bar.clear()?;
            let color = self.theme.tokens.get_val().foreground;
            bar.push_with::<Text, _>(move |label, _| {
                label
                    .text(format!("  {name}  "))
                    .color(color)
                    .family(gfx_ui_shadcn::theme::FONT_FAMILY)
                    .font_size(13.)
                    .weight(gfx_ui::text::TextWeight::MEDIUM)
                    .automation_id(format!("{name}-heading"));
                Ok(())
            })?;
            let aa = match output.filter {
                Filter::Smaa => "SMAA",
                Filter::Off => "AA off",
                f => f.label(),
            };
            self.named_button(bar, format!("{name} AA"), aa.into(), false, move |p| {
                let filter = p.studio.borrow().successor(output.filter);
                p.configure_output(game, filter, output.scale)
            })?;
            self.named_button(
                bar,
                format!("{name} resolution"),
                format!("{:.0}%", output.scale * 100.),
                false,
                move |p| {
                    let scale = [0.5, 0.75, 1., 1.25, 1.5]
                        .into_iter()
                        .find(|&v| v > output.scale + 0.001)
                        .unwrap_or(0.5);
                    p.configure_output(game, output.filter, scale)
                },
            )?;
            if game && edit {
                let fixed = self.studio.borrow().game_view.camera.is_some();
                self.button(bar, "Set game camera", fixed, |p| {
                    p.edit(|s| s.game_view.camera = Some(s.camera));
                    p.view_bars()
                })?;
                if fixed {
                    self.button(bar, "Auto frame game", false, |p| {
                        p.edit(|s| s.game_view.camera = None);
                        p.view_bars()
                    })?;
                }
            }
        }
        Ok(())
    }
    fn configure_output(&self, game: bool, filter: Filter, scale: f32) -> Result<()> {
        if self.transport.editing.get_val() {
            self.edit(|s| {
                if game {
                    s.game_view.filter = filter;
                    s.game_view.scale = scale;
                } else {
                    s.settings.filter = filter;
                    s.settings.scale = scale;
                }
            });
            if self.tab.get() == 2 {
                self.inspect()?;
            }
        } else {
            if game {
                self.transport
                    .game
                    .borrow_mut()
                    .configure_view(filter, scale);
            } else {
                let mut s = self.studio.borrow_mut();
                s.settings.filter = filter;
                s.settings.scale = scale;
            }
            self.navigate(|_| {});
        }
        self.view_bars()
    }
}
