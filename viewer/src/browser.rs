//! File browsing and live reload belong to the active document. A monotonically
//! increasing subscription ID rejects late notifications from a previous scene.
use crate::panel::{Message, Panel};
use anyhow::Result;
use gfx_ui::{
    build::Widget, elements::DynChildren, ids::ElementId, layout::StyleExt, prelude::*, var::State,
};
use gfx_ui_shadcn::button::{Button, ButtonEvents, ButtonProps, ButtonSize, ButtonVariant};
use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
};
use tileink_runtime::library::{Change, Library, Watch};

pub struct Browser {
    pub view: ElementId,
    pub browsing: Cell<bool>,
    subscription: RefCell<Option<(Library, Watch)>>,
    generation: Cell<u64>,
    files: RefCell<Vec<PathBuf>>,
    page: Cell<usize>,
}
impl Browser {
    pub fn new(view: ElementId) -> Self {
        Self {
            view,
            browsing: Cell::default(),
            subscription: RefCell::default(),
            generation: Cell::default(),
            files: RefCell::default(),
            page: Cell::default(),
        }
    }
}
impl Panel {
    pub fn watch_assets(&self) {
        let Some(tx) = self.sender.get().cloned() else {
            return;
        };
        let b = &self.browser;
        let spec = Library {
            assets: self.project.borrow().as_ref().map(|p| p.assets.clone()),
            sources: self.studio.borrow().sources(),
        };
        if b.subscription
            .borrow()
            .as_ref()
            .is_some_and(|(previous, _)| previous == &spec)
        {
            return;
        }
        let id = b.generation.get() + 1;
        b.generation.set(id);
        let old = b.subscription.take();
        if old
            .as_ref()
            .and_then(|(previous, _)| previous.assets.as_ref())
            != spec.assets.as_ref()
        {
            b.files.borrow_mut().clear();
            b.browsing.set(false);
            b.page.set(0);
        }
        if spec.assets.is_none() && spec.sources.files().next().is_none() {
            return;
        }
        match spec.watch(move |change| {
            let _ = tx.send(Message::Library(id, change));
        }) {
            Ok(handle) => {
                b.subscription.replace(Some((spec, handle)));
            }
            Err(error) => self.status.set(format!("File monitoring failed · {error}")),
        }
    }
    pub fn library_changed(&self, id: u64, change: Change) -> Result<()> {
        if self.browser.generation.get() != id {
            return Ok(());
        }
        match change {
            Change::Prefab(path) => {
                let result = self.studio.borrow_mut().sync_prefab(&path);
                match result {
                    Ok(()) => self.rebuild()?,
                    Err(e) => self.status.set(format!("Prefab sync failed · {e}")),
                }
            }
            Change::Files(files) => {
                self.browser.files.replace(files);
                self.assets()?;
            }
            Change::Assets(candidate) => {
                let result = self.studio.borrow_mut().apply_reload(*candidate);
                match result {
                    Ok(_) => {
                        self.transport
                            .game
                            .borrow_mut()
                            .reload_assets(&self.studio.borrow());
                        if self.transport.editing.get_val() {
                            self.inspect()?;
                        }
                        self.navigate(|_| {});
                    }
                    Err(e) => self.status.set(format!("Reload skipped · {e}")),
                }
            }
            Change::Error(e) => self.status.set(format!("Reload failed · {e}")),
        }
        Ok(())
    }
    pub fn asset_tabs(&self) -> Result<bool> {
        let Some(project) = self.project.borrow().clone() else {
            return Ok(false);
        };
        let b = &self.browser;
        let files = b.files.borrow();
        let visible = b.browsing.get();
        let panel = self.clone();
        let count = files.len();
        self.assets.push_with::<DynChildren, _>(move |bar, _| {
            bar.flex_direction(flex_row()).gap(px(3.));
            for (label, browse) in [
                ("In scene".to_owned(), false),
                (format!("Files  {count}"), true),
            ] {
                panel.button(&bar.handle(), label, visible == browse, move |p| {
                    p.browser.browsing.set(browse);
                    p.assets()
                })?;
            }
            Ok(())
        })?;
        if !visible {
            return Ok(false);
        }
        if files.is_empty() {
            self.caption(
                &self.assets,
                State::new("No models or HDR files in assets".into()),
            )?;
        }
        let pages = count.div_ceil(3).max(1);
        let page = b.page.get().min(pages - 1);
        if pages > 1 {
            self.button(
                &self.assets,
                format!("Page {}   /   {pages}     Next page", page + 1),
                false,
                move |p| {
                    p.browser.page.set((page + 1) % pages);
                    p.assets()
                },
            )?;
        }
        for path in files.iter().skip(page * 3).take(3) {
            let relative = path
                .strip_prefix(&project.assets)
                .unwrap_or(path)
                .to_string_lossy();
            let label = crate::library::shorten(&relative, 25);
            let file = path.clone();
            let p = self.clone();
            self.assets.push_with::<Button, _>(move |row, ctx| {
                let button_file = file.clone();
                let panel = p.clone();
                let icon = crate::chrome::icon("M4 3h11l5 5v13H4zM14 3v6h6M8 13h8m-8 4h5");
                row.configure(
                    ctx,
                    &p.theme,
                    ButtonProps {
                        label: &label,
                        leading_icon: Some(&icon),
                        size: ButtonSize::Sm,
                        variant: ButtonVariant::Ghost,
                        ..Default::default()
                    },
                    ButtonEvents::new(move |_| panel.open_path(button_file.clone(), true)),
                )?;
                row.automation_id(label);
                row.surface
                    .justify_content(justify_flex_start())
                    .clip_children(true);
                row.root.on_drag_ended(ctx, move |e| {
                    let target = p.browser.view;
                    if !e.event.cancelled
                        && p.transport.editing.get_val()
                        && let Some((x, y)) = e.global_pos(target)
                    {
                        let (w, h) = e.size(target)?;
                        if (x..x + w).contains(&e.event.x) && (y..y + h).contains(&e.event.y) {
                            p.open_path(file.clone(), true)?;
                        }
                    }
                    Ok(())
                });
                Ok(())
            })?;
        }
        Ok(true)
    }
}
