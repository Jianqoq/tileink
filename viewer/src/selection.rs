//! Search is a view filter. Selection uses the underlying scene indices and
//! is rebuilt after structural edits. Never apply a stale range to another scene.
use crate::panel::Panel;
use anyhow::Result;
use gfx_ui::{build::Widget, input::ModifiersState as Mod};
use tileink_runtime::editor::Batch;
impl Panel {
    pub fn search_box(
        &self,
        search: &mut Box<gfx_ui_shadcn::input::Input>,
        ctx: &mut gfx_ui::build::BuildContext,
    ) -> Result<()> {
        use gfx_ui_shadcn::input::*;
        let p = self.clone();
        search.configure(
            ctx,
            &self.theme,
            &InputState::new(""),
            InputProps {
                accessible_name: "Search scene",
                placeholder: "Search scene…",
            },
            InputEvents::new(move |change| {
                p.query.replace(change.value.trim().to_owned());
                p.page.set(0);
                p.nodes()
            }),
        )?;
        crate::properties::compact(search);
        search.automation_id("Search scene");
        Ok(())
    }
    pub fn choose(&self, index: usize, mods: Mod) -> Result<()> {
        let mut selected = self.selection.borrow().clone();
        if mods.contains(Mod::SHIFT) {
            let s = self.studio.borrow();
            let rows = self.visible_nodes(&s);
            let at = |id| rows.iter().position(|r| r.index == id);
            let last = at(index).unwrap_or(0);
            let first = at(s.selected).unwrap_or(last);
            selected = rows[first.min(last)..=first.max(last)]
                .iter()
                .map(|r| r.index)
                .collect();
            selected.retain(|&i| i != index);
            selected.insert(0, index);
        } else if mods.intersects(Mod::CONTROL | Mod::SUPER) {
            if selected.contains(&index) {
                if selected.len() > 1 {
                    selected.retain(|&i| i != index);
                }
            } else {
                selected.insert(0, index);
            }
        } else {
            return self.select(index);
        }
        self.select_group(selected)
    }
    pub fn batch_edit(&self, action: Batch) -> Result<()> {
        if !self.transport.editing.get_val() || self.gesture.get().is_some() {
            return Ok(());
        }
        let selected = self.selection.borrow().clone();
        let changed = self.studio.borrow_mut().batch(&selected, action);
        match changed {
            Ok(set) => {
                self.update_title();
                self.view_bars()?;
                self.select_group(set)
            }
            Err(e) => {
                self.status.set(e.to_string());
                Ok(())
            }
        }
    }
    pub fn batch_commands(
        &self,
        root: &gfx_ui::elements::Rect,
        ctx: &mut gfx_ui::build::BuildContext,
    ) -> Result<()> {
        use crate::preferences::Binding;
        use gfx_ui::{
            command::{Command, Shortcut},
            input::{Key, NamedKey},
        };
        for (id, key, action) in [
            ("Duplicate selection", Some('d'), Some(Batch::Duplicate)),
            ("Delete selection", None, Some(Batch::Delete)),
            ("Select results", Some('a'), None),
        ] {
            let chord = if let Some(key) = key {
                let binding = Binding { key, shift: false };
                binding.shortcut()
            } else {
                Shortcut::new(Key::Named(NamedKey::Delete))
            };
            let p = self.clone();
            root.register_command(
                ctx,
                &Command::new(format!("studio.batch.{id}"), id, move |_| {
                    if p.gesture.get().is_some() {
                        return Ok(());
                    }
                    if let Some(act) = action {
                        return p.batch_edit(act);
                    }
                    let hits = p.studio.borrow().search_entities(&p.query.borrow());
                    if !hits.is_empty() && p.transport.editing.get_val() {
                        p.select_group(hits)?;
                    }
                    Ok(())
                })
                .with_enabled_state(&self.settings.workspace)
                .shortcut(chord)
                .allow_shortcuts_in_text_inputs(false),
            )?;
        }
        Ok(())
    }
}
