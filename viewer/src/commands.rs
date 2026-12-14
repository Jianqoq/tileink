//! Editor commands keep file dialogs and dirty-state decisions outside paint.
use crate::panel::{Imported, Message, Panel};
use anyhow::Result;
use gfx_ui::elements::DynChildrenHandle;
use tileink_runtime::editor::Loaded;

#[derive(Clone, Copy, Debug)]
pub enum Action {
    Open,
    Import,
    Save,
    SaveAs,
    Undo,
    Redo,
}
impl Action {
    pub const ALL: [Self; 6] = [
        Self::Open,
        Self::Import,
        Self::Save,
        Self::SaveAs,
        Self::Undo,
        Self::Redo,
    ];
    pub const FILES: [Self; 4] = [Self::Open, Self::Import, Self::Save, Self::SaveAs];
    pub fn label(self) -> &'static str {
        match self {
            Self::Open => "Open…",
            Self::Import => "Import model…",
            Self::Save => "Save",
            Self::SaveAs => "Save as…",
            Self::Undo => "Undo",
            Self::Redo => "Redo",
        }
    }
    pub fn binding(self) -> crate::preferences::Binding {
        let (key, shift) = match self {
            Self::Open => ('o', false),
            Self::Import => ('i', false),
            Self::Save => ('s', false),
            Self::SaveAs => ('s', true),
            Self::Undo => ('z', false),
            Self::Redo => ('z', true),
        };
        crate::preferences::Binding { key, shift }
    }
    pub fn id(self) -> String {
        format!("studio.{self:?}")
    }
}

impl Panel {
    pub fn update_title(&self) {
        let studio = self.studio.borrow();
        let label = studio
            .path
            .as_deref()
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str())
            .unwrap_or(&studio.model.name);
        let project = self.project.borrow();
        let prefix = project
            .as_ref()
            .map(|p| format!("{}   /   ", p.name))
            .unwrap_or_default();
        self.file.set(format!(
            "{prefix}{}{}",
            label,
            if studio.dirty() { "   •" } else { "" }
        ));
    }
    pub(crate) fn save(&self, save_as: bool) -> bool {
        let current = self.studio.borrow().path.clone();
        let path = if let Some(path) = current.filter(|_| !save_as) {
            path
        } else {
            let Some(mut path) = rfd::FileDialog::new()
                .set_title("Save Bevy scene")
                .add_filter("Tileink scene", &["tkscene"])
                .set_file_name("Scene.tkscene")
                .save_file()
            else {
                return false;
            };
            if path.extension().is_none() {
                path.set_extension("tkscene");
            }
            path
        };
        let result = self.studio.borrow_mut().save_scene(&path);
        match result {
            Ok(()) => {
                self.update_title();
                self.status.set(format!(
                    "Saved {}",
                    path.file_name().unwrap_or_default().to_string_lossy()
                ));
                true
            }
            Err(error) => {
                self.status.set(format!("Save failed · {error}"));
                false
            }
        }
    }
    pub fn may_discard(&self) -> bool {
        if !self.studio.borrow().dirty() {
            return true;
        }
        match rfd::MessageDialog::new()
            .set_title("Tileink Studio")
            .set_description(
                "Save the scene before continuing? Choosing No discards unsaved edits.",
            )
            .set_buttons(rfd::MessageButtons::YesNoCancel)
            .show()
        {
            rfd::MessageDialogResult::Yes => self.save(false),
            rfd::MessageDialogResult::No => true,
            _ => false,
        }
    }
    pub fn hierarchy_tools(&self, bar: &DynChildrenHandle) -> Result<()> {
        self.button(bar, "Add", true, Self::create_menu)?;
        for (name, remove) in [("Duplicate", false), ("Delete", true)] {
            self.button(bar, name, false, move |p| {
                use tileink_runtime::editor::Batch;
                p.batch_edit(if remove {
                    Batch::Delete
                } else {
                    Batch::Duplicate
                })
            })?;
        }
        Ok(())
    }
    fn open_file(&self, import: bool) -> Result<()> {
        let dialog = rfd::FileDialog::new();
        let path = if import {
            dialog
                .set_title("Add model or scene layer")
                .add_filter(
                    "Models, scenes and prefabs",
                    &["glb", "gltf", "obj", "stl", "tkprefab", "tkscene"],
                )
                .pick_file()
        } else {
            dialog
                .add_filter(
                    "Scenes and lighting",
                    &["tkscene", "gltf", "glb", "obj", "stl", "hdr", "exr"],
                )
                .add_filter("Tileink scene", &["tkscene"])
                .add_filter("Environment", &["hdr", "exr"])
                .add_filter("glTF 2.0", &["gltf", "glb"])
                .add_filter("Wavefront", &["obj"])
                .add_filter("Stereolithography", &["stl"])
                .pick_file()
        };
        let Some(path) = path else { return Ok(()) };
        self.open_path(path, import)
    }
    pub fn open_path(&self, path: std::path::PathBuf, import: bool) -> Result<()> {
        let layer = import
            && path
                .extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("tkscene"));
        let prefab = path
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("tkprefab"));
        let tx = self
            .sender
            .get()
            .ok_or_else(|| anyhow::anyhow!("window not mounted"))?
            .clone();
        let id = self.request.get() + 1;
        self.request.set(id);
        let sky = path
            .extension()
            .is_some_and(|v| v.eq_ignore_ascii_case("hdr") || v.eq_ignore_ascii_case("exr"));
        self.status.set(
            if sky {
                "Integrating environment…"
            } else if layer {
                "Loading scene layer…"
            } else if prefab {
                "Loading prefab…"
            } else if import {
                "Importing model…"
            } else {
                "Opening scene…"
            }
            .into(),
        );
        let catalog = self.studio.borrow().scene.catalog().clone();
        std::thread::Builder::new()
            .name("scene-import".into())
            .spawn(move || {
                let message = if prefab || (import && !sky) {
                    let result = if layer {
                        tileink_runtime::editor::PreparedLayer::read(&path, catalog)
                            .map(Box::new)
                            .map(Imported::Layer)
                    } else if prefab {
                        tileink_runtime::editor::PreparedPrefab::read(&path)
                            .map(Box::new)
                            .map(Imported::Prefab)
                    } else {
                        tileink_runtime::editor::Import::read(path)
                            .map(Box::new)
                            .map(Imported::Model)
                    };
                    Message::Imported(id, result.map_err(|e| format!("{e:#}")))
                } else if sky {
                    let result =
                        tileink_runtime::asset::environment(&path).map_err(|e| format!("{e:#}"));
                    Message::Environment(id, path, result)
                } else {
                    Message::Loaded(
                        id,
                        Box::new(Loaded::open_with(path, catalog).map_err(|e| format!("{e:#}"))),
                    )
                };
                let _ = tx.send(message);
            })?;
        Ok(())
    }
    pub fn run_action(&self, action: Action) -> Result<()> {
        if self.settings.open.get_val() {
            self.toggle_settings()?;
        }
        if !self.transport.editing.get_val() {
            self.status.set("Stop playback to edit the scene".into());
            return Ok(());
        }
        if self.gesture.get().is_some() {
            return Ok(());
        }
        use Action::*;
        match action {
            Open | Import => self.open_file(matches!(action, Import))?,
            Save | SaveAs => {
                self.save(matches!(action, SaveAs));
            }
            Undo | Redo => {
                let done = if matches!(action, Redo) {
                    self.studio.borrow_mut().redo()
                } else {
                    self.studio.borrow_mut().undo()
                };
                if done {
                    self.rebuild()?;
                } else {
                    self.status
                        .set(format!("Nothing to {}", action.label().to_lowercase()));
                }
            }
        }
        Ok(())
    }
    pub fn history_tools(&self, bar: &DynChildrenHandle) -> Result<()> {
        for action in [Action::Undo, Action::Redo] {
            self.button(bar, action.label(), false, move |p| p.run_action(action))?;
        }
        Ok(())
    }
    pub fn shortcuts(
        &self,
        root: &gfx_ui::elements::Rect,
        ctx: &mut gfx_ui::build::BuildContext,
    ) -> Result<()> {
        use gfx_ui::{
            build::Widget,
            command::{Command, Shortcut},
            input::Key,
        };
        self.batch_commands(root, ctx)?;
        let close = self.clone();
        root.register_command(
            ctx,
            &Command::new("studio.back", "Back to editor", move |_| {
                close.toggle_settings()
            })
            .with_enabled_state(&self.settings.open)
            .shortcut(Shortcut::new(Key::Named(gfx_ui::input::NamedKey::Escape)))
            .allow_shortcuts_in_text_inputs(true),
        )?;
        for action in Action::ALL {
            let panel = self.clone();
            let chord = self.settings.values.get().keys[action as usize].shortcut();
            let command = Command::new(action.id(), action.label(), move |_| {
                panel.run_action(action)
            })
            .with_enabled_state(&self.settings.workspace)
            .shortcut(chord)
            .allow_shortcuts_in_text_inputs(!matches!(action, Action::Undo | Action::Redo));
            root.register_command(ctx, &command)?;
        }
        Ok(())
    }
    pub fn viewport_tools(&self) -> Result<()> {
        let bar = &self.viewport_tools;
        bar.clear()?;
        self.button(bar, "Frame all", false, |p| {
            p.navigate(|s| s.focus(false));
            Ok(())
        })?;
        self.button(bar, "Focus", false, |p| {
            p.navigate(|s| s.focus(true));
            Ok(())
        })?;
        use tileink_runtime::editor::gizmo::Tool::*;
        for (label, tool) in [
            ("Orbit", Orbit),
            ("Pan", Pan),
            ("Move", Move),
            ("Rotate", Rotate),
            ("Scale", Scale),
        ] {
            self.button(bar, label, self.tool.get() == tool, move |p| {
                p.tool.set(tool);
                p.update_mode();
                p.viewport_tools()?;
                p.navigate(|_| {});
                Ok(())
            })?;
        }
        self.button(bar, "Grid", self.settings.values.get().grid, |p| {
            let mut values = p.settings.values.get();
            values.grid = !values.grid;
            p.settings.values.set(values);
            p.viewport_tools()?;
            p.navigate(|_| {});
            Ok(())
        })
    }
    pub fn inspector_tabs(&self) -> Result<()> {
        self.hosted().inspector_tabs_here()
    }
    fn inspector_tabs_here(&self) -> Result<()> {
        let bar = &self.tabs;
        bar.clear()?;
        self.scroll.scroll_to(0., 0.)?;
        let ui = self.studio.borrow().ui_selected();
        let tabs = if ui {
            [("Interface", 3), ("Transform", 1), ("Render", 2)]
        } else {
            [("Transform", 1), ("Material", 0), ("Render", 2)]
        };
        for (name, tab) in tabs {
            self.button(bar, name, self.tab.get() == tab, move |p| {
                p.tab.set(tab);
                if tab != 0 {
                    p.graph_close()?;
                }
                if tab == 3 {
                    p.component.set(Some(tileink_runtime::editor::ui::path()));
                }
                p.interface.set(Default::default());
                p.inspector_tabs()?;
                p.inspect()
            })?;
        }
        Ok(())
    }
}
