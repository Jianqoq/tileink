use anyhow::Result;
use gfx_ui::message::MessageSender;
use gfx_ui::{
    elements::{CanvasScene, DynChildrenHandle},
    lib::peniko::kurbo::Rect,
    var::State,
};
use gfx_ui_shadcn::theme::Theme;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use tileink::PatternSampling;
use tileink_runtime::{
    editor::Loaded,
    studio::{Filter, Studio},
};

pub enum Message {
    Frame(u64, String),
    Tick(u64),
    Imported(u64, Box<Result<tileink_runtime::editor::Import, String>>),
    Loaded(u64, Box<Result<Loaded, String>>),
    Environment(
        u64,
        std::path::PathBuf,
        Result<tileink::scene3d::pbr::EnvironmentMap, String>,
    ),
}

#[derive(Clone)]
pub struct Panel {
    pub transport: Rc<crate::transport::Transport>,
    pub sender: Rc<std::cell::OnceCell<MessageSender>>,
    pub generation: Rc<Cell<u64>>,
    pub samples: Rc<Cell<u8>>,
    pub request: Rc<Cell<u64>>,
    pub studio: Rc<RefCell<Studio>>,
    pub theme: Theme,
    pub scene: State<CanvasScene>,
    pub status: State<String>,
    pub output: State<String>,
    pub file: State<String>,
    pub tree: DynChildrenHandle,
    pub assets: DynChildrenHandle,
    pub asset_page: Rc<Cell<usize>>,
    pub inspector: DynChildrenHandle,
    pub tabs: DynChildrenHandle,
    pub viewport_tools: DynChildrenHandle,
    pub heading: State<String>,
    pub page: Rc<Cell<usize>>,
    pub tab: Rc<Cell<usize>>,
    pub component: Rc<Cell<Option<&'static str>>>,
    pub part: Rc<Cell<usize>>,
    pub tool: Rc<Cell<tileink_runtime::editor::gizmo::Tool>>,
    pub gesture: Rc<Cell<Option<tileink_runtime::editor::gizmo::Gesture>>>,
    pub settings: Rc<crate::settings::Settings>,
}
impl Panel {
    pub fn receive(&self, msg: Message) -> Result<()> {
        // A background import may finish with the pointer still down. Commit
        // that preview against its original selection before switching assets.
        if let Message::Imported(id, _) | Message::Loaded(id, _) | Message::Environment(id, _, _) =
            &msg
            && *id == self.request.get()
            && let Some(op) = self.gesture.take()
        {
            self.navigate(|s| op.finish(s, false));
            self.update_title();
            self.inspect()?;
        }
        match msg {
            Message::Tick(id) if id == self.generation.get() => self.tick(id)?,
            Message::Frame(id, stats) if self.generation.get() == id => {
                let prefs = self.settings.values.get();
                self.status
                    .set(if prefs.metrics { stats } else { String::new() });
                if self.transport.mode() == tileink_runtime::playback::Mode::Playing {
                    self.transport.schedule(id, prefs.fps);
                } else if self.samples.get() > 0 {
                    self.samples.set(self.samples.get() - 1);
                    self.publish();
                }
            }
            Message::Environment(id, path, result) if self.request.get() == id => match result {
                Ok(map) => {
                    self.edit(|s| s.set_environment(Some((path, map))));
                    self.inspect()?;
                }
                Err(e) => self.status.set(format!("Could not load environment · {e}")),
            },
            Message::Imported(id, result) if id == self.request.get() => {
                let result = (*result).and_then(|new| {
                    self.studio
                        .borrow_mut()
                        .import(new)
                        .map_err(|e| e.to_string())
                });
                if let Err(e) = result {
                    self.status.set(format!("Could not import · {e}"));
                } else {
                    self.tab.set(1);
                    self.inspector_tabs()?;
                    self.rebuild()?;
                }
            }
            Message::Loaded(id, result) if self.request.get() == id => match *result {
                Ok(model) => {
                    if !self.may_discard() {
                        self.status.set("Open cancelled".into());
                        return Ok(());
                    }
                    if let Err(error) = self.studio.borrow_mut().replace_scene(model.activate()) {
                        self.status
                            .set(format!("Could not prepare model · {error}"));
                        return Ok(());
                    }
                    self.page.set(0);
                    self.tab.set(1);
                    self.inspector_tabs()?;
                    self.rebuild()?;
                }
                Err(e) => self.status.set(format!("Could not open model · {e}")),
            },
            _ => {}
        }
        Ok(())
    }
    pub fn edit(&self, apply: impl FnOnce(&mut Studio)) {
        self.change(None, true, apply);
    }
    pub fn change(
        &self,
        field: Option<&'static str>,
        reset: bool,
        apply: impl FnOnce(&mut Studio),
    ) {
        self.navigate(|s| {
            if reset {
                s.reset_history();
            }
            s.edit(field, apply);
        });
        self.update_title();
    }
    pub fn navigate(&self, apply: impl FnOnce(&mut Studio)) {
        let mut state = self.studio.borrow_mut();
        apply(&mut state);
        self.samples.set(if state.settings.filter == Filter::Taa {
            7
        } else {
            0
        });
        drop(state);
        self.publish();
    }
    pub fn publish(&self) {
        let transport = self.transport.clone();
        let settings = transport
            .game
            .borrow()
            .settings()
            .unwrap_or(self.studio.borrow().settings);
        let scale = settings.scale;
        let studio = self.studio.clone();
        let tx = self.sender.clone();
        let generation = self.generation.get() + 1;
        self.generation.set(generation);
        let tool = self.tool.get();
        let active = self.gesture.get().map(|g| g.axis);
        let prefs = self.settings.values.get();
        self.scene.set(CanvasScene::new(move |canvas, m| {
            let size =
                [m.width, m.height].map(|d| (d * m.scale_factor * scale).round().max(1.) as u32);
            let extent = glam::Vec2::new(m.width, m.height);
            if transport.editing.get_val() {
                studio.borrow_mut().prepare_view(size);
                crate::viewport::backdrop(canvas, &studio.borrow(), extent, prefs.grid);
            } else {
                tileink_runtime::backdrop(canvas, extent.x.into(), extent.y.into());
            }
            let playback = transport.clone();
            let live = studio.clone();
            let tx = tx.clone();
            canvas.push_viewport(
                Rect::new(0., 0., m.width.into(), m.height.into()),
                size.into(),
                PatternSampling::Bilinear,
                move |ctx| {
                    let (image, stats) = if playback.editing.get_val() {
                        let mut studio = live.borrow_mut();
                        (studio.render(ctx, size)?, studio.stats.clone())
                    } else {
                        playback.game.borrow_mut().draw(ctx, size)?
                    };
                    // Deliver measurements after painting. No widget mutations
                    // or recursive rebuilds during Canvas recording.
                    if let Some(tx) = tx.get() {
                        let _ = tx.send(Message::Frame(generation, stats));
                    }
                    Ok(image)
                },
            );
            if transport.editing.get_val() {
                crate::viewport::overlay(
                    canvas,
                    &studio.borrow(),
                    extent,
                    tool,
                    active,
                    prefs.compass,
                );
            } else {
                transport
                    .game
                    .borrow()
                    .overlay(canvas, [m.width as u32, m.height as u32]);
            }
            Ok(())
        }));
    }
    pub fn rebuild(&self) -> Result<()> {
        self.update_title();
        let index = self.studio.borrow().selected;
        self.select(index)
    }
    pub fn select(&self, index: usize) -> Result<()> {
        self.studio.borrow_mut().selected = index;
        if self.tab.get() == 3 {
            self.tab.set(1);
            self.inspector_tabs()?;
        }
        self.part.set(0);
        {
            let s = self.studio.borrow();
            let name = crate::library::shorten(s.scene.name(index), 18);
            self.heading.set(format!(
                "Inspector    #{}    /    {name}",
                s.scene.object(index).id
            ));
        }
        self.asset_page
            .set(self.studio.borrow().entity_asset(index) / 3);
        self.assets()?;
        self.page.set(index / 7);
        self.nodes()?;
        self.navigate(|_| {});
        self.inspect()
    }
    fn nodes(&self) -> Result<()> {
        let s = self.studio.borrow();
        let tree = &self.tree;
        tree.clear()?;
        let count = s.scene.len();
        let unit = if count == 1 { "entity" } else { "entities" };
        self.caption(tree, State::new(format!("{count} {unit}")))?;
        let page = self.page.get();
        let visible = s.effective_visibility();
        for (i, &shown) in visible.iter().enumerate().skip(page * 7).take(7) {
            let mut depth = 0;
            let mut parent = s.scene.parent(i);
            while let Some(idx) = parent {
                depth += 1;
                parent = s.scene.parent(idx);
            }
            let label = crate::library::shorten(s.scene.name(i), 20 - depth.min(4) * 2);
            self.tree_item(i, label, shown, s.selected == i, depth)?;
        }
        if page > 0 {
            self.button(tree, "Previous", false, |p| {
                p.page.set(p.page.get() - 1);
                p.nodes()
            })?;
        }
        if (page + 1) * 7 < count {
            self.button(tree, "Next", false, |p| {
                p.page.set(p.page.get() + 1);
                p.nodes()
            })?;
        }
        self.button(
            tree,
            if s.scene.object(s.selected).visible {
                "Hide selected"
            } else {
                "Show selected"
            },
            true,
            |p| {
                p.edit(|s| s.scene.toggle(s.selected));
                p.nodes()
            },
        )?;
        for warning in s.model.warnings.iter().take(1) {
            self.caption(tree, State::new(warning.clone()))?;
        }
        Ok(())
    }
}
