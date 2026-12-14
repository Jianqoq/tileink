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
#[test]
fn settling_includes_a_complete_cycle_for_either_visible_camera() {
    use tileink_runtime::studio::Filter;
    let n = tileink::scene3d::AntiAliasing::TAA_SAMPLES;
    let settle_frames = |scene: Option<Filter>, game: Option<Filter>, profiling| {
        let settings = |filter| tileink_runtime::studio::Settings {
            filter,
            ..Default::default()
        };
        settling([scene.map(settings), game.map(settings)], profiling)
    };
    assert_eq!(settle_frames(Some(Filter::Taa), None, false) + 1, n);
    assert_eq!(
        settle_frames(Some(Filter::Fxaa), Some(Filter::Taa), true) + 1,
        n
    );
    assert_eq!(settle_frames(None, Some(Filter::Off), false), 0);
    assert_eq!(settle_frames(None, Some(Filter::Msaa4), true), 3);
}
#[test]
fn ray_history_needs_samples_even_with_no_aa() {
    use tileink_runtime::studio::Filter;
    let mut s = tileink_runtime::studio::Settings {
        filter: Filter::Off,
        ..Default::default()
    };
    assert_eq!(lighting_frames(s), 0);
    s.ray_reflections = true;
    assert!(lighting_frames(s) >= 7);
    s.ray_reflections = false;
    s.dynamic_gi = true;
    assert_eq!(lighting_frames(s), 2);
}
use tileink_runtime::{editor::Loaded, studio::Studio};

type TreeRows = Vec<(gfx_ui::ids::ElementId, Option<usize>)>;
fn lighting_frames(s: tileink_runtime::studio::Settings) -> u8 {
    // Spatial AA and disabled AA still need the secondary-ray denoiser
    // to gather independent samples before an idle viewport stops drawing.
    let history = if s.ray_shadows || s.ray_reflections || s.ray_gi {
        15
    } else {
        0
    };
    history.max(if s.filter.temporal() {
        tileink::scene3d::AntiAliasing::TAA_SAMPLES - 1
    } else {
        0
    }) + if s.dynamic_gi { 2 } else { 0 }
}
fn settling(views: [Option<tileink_runtime::studio::Settings>; 2], profiling: bool) -> u8 {
    views
        .into_iter()
        .flatten()
        .map(lighting_frames)
        .max()
        .unwrap_or(0)
        .max(if profiling { 3 } else { 0 })
}
type OpenProject = Result<(tileink_runtime::project::Project, Loaded), String>;
pub enum Imported {
    Layer(Box<tileink_runtime::editor::PreparedLayer>),
    Model(Box<tileink_runtime::editor::Import>),
    Prefab(Box<tileink_runtime::editor::PreparedPrefab>),
}
pub enum Message {
    Traced(Result<std::path::PathBuf, String>),
    Baked(Result<tileink_runtime::editor::bake::Capture, String>),
    RefreshInspector,
    MaterialsReady(u64),
    Library(u64, tileink_runtime::library::Change),
    Project(u64, Box<OpenProject>),
    Build(String, bool),
    Frame(u64, String, Option<tileink::NativeMemory>),
    Tick(u64),
    Imported(u64, Result<Imported, String>),
    Loaded(u64, Box<Result<Loaded, String>>),
    Environment(
        u64,
        std::path::PathBuf,
        Result<tileink::scene3d::pbr::EnvironmentMap, String>,
    ),
}

#[derive(Clone)]
pub struct Panel {
    pub probe: Rc<Cell<crate::routes::Probe>>,
    pub bones: Rc<Cell<bool>>,
    pub land: Rc<crate::terrain::Tools>,
    pub graph: Rc<crate::material::Editor>,
    pub baking: Rc<Cell<bool>>,
    pub tracing: Rc<Cell<bool>>,
    pub path_samples: Rc<Cell<u32>>,
    pub path_bounces: Rc<Cell<u32>>,
    pub profiler: Rc<crate::profiler::Profiler>,
    pub dock: Rc<crate::dock::Workspace>,
    pub views: Rc<crate::views::Views>,
    pub browser: Rc<crate::browser::Browser>,
    pub project: Rc<RefCell<Option<tileink_runtime::project::Project>>>,
    pub iteration: Rc<crate::iteration::Iteration>,
    pub build: Rc<crate::project::Build>,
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
    pub selection: Rc<RefCell<Vec<usize>>>,
    pub query: Rc<RefCell<String>>,
    pub tree: DynChildrenHandle,
    pub tree_rows: Rc<RefCell<TreeRows>>,
    pub tree_root: gfx_ui::ids::ElementId,
    pub assets: DynChildrenHandle,
    pub asset_tabs: DynChildrenHandle,
    pub tree_scroll: gfx_ui_shadcn::scroll_area::ScrollAreaContext,
    pub folded: Rc<RefCell<std::collections::HashSet<u32>>>,
    pub asset_page: Rc<Cell<usize>>,
    pub scroll: gfx_ui_shadcn::scroll_area::ScrollAreaContext,
    pub inspect_pending: Rc<Cell<bool>>,
    pub interface: Rc<Cell<crate::interface::Page>>,
    pub inspector: DynChildrenHandle,
    pub tabs: DynChildrenHandle,
    pub viewport_tools: DynChildrenHandle,
    pub heading: State<String>,
    pub page: Rc<Cell<usize>>,
    pub tab: Rc<Cell<usize>>,
    pub game_effects: Rc<Cell<bool>>,
    pub render_page: Rc<Cell<usize>>,
    pub timeline: Rc<Cell<crate::timeline::Cursor>>,
    pub component: Rc<Cell<Option<&'static str>>>,
    pub tool: Rc<Cell<tileink_runtime::editor::gizmo::Tool>>,
    pub gesture: Rc<Cell<Option<crate::navigation::Drag>>>,
    pub settings: Rc<crate::settings::Settings>,
}
impl Panel {
    pub fn receive(&self, msg: Message) -> Result<()> {
        let (msg, project) = match msg {
            Message::Project(id, result) => match *result {
                Ok((project, loaded)) => (Message::Loaded(id, Box::new(Ok(loaded))), Some(project)),
                Err(e) => (Message::Loaded(id, Box::new(Err(e))), None),
            },
            Message::Baked(result) => {
                self.baking.set(false);
                let result = result.and_then(|capture| {
                    self.studio
                        .borrow_mut()
                        .commit_bake(capture)
                        .map_err(|e| e.to_string())
                });
                if let Err(e) = result {
                    self.status.set(format!("Bake skipped · {e}"));
                } else {
                    self.update_title();
                    self.navigate(|_| {});
                }
                return self.inspect();
            }
            Message::Traced(result) => {
                self.tracing.set(false);
                self.status.set(match result {
                    Ok(path) => format!(
                        "Rendered · {}",
                        path.file_name().unwrap_or_default().to_string_lossy()
                    ),
                    Err(e) => format!("Render failed · {e}"),
                });
                return self.inspect();
            }
            Message::RefreshInspector => {
                self.inspect_pending.set(false);
                return self.draw_inspector();
            }
            Message::Library(id, change) => return self.library_changed(id, change),
            Message::Build(line, done) => {
                self.build.append(line, done);
                if done {
                    self.try_compile()?;
                }
                return Ok(());
            }
            other => (other, None),
        };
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
            Message::MaterialsReady(id) if id == self.generation.get() => {
                self.navigate(|s| s.reset_history());
            }
            Message::Tick(id) if id == self.generation.get() => self.tick(id)?,
            Message::Frame(id, stats, memory) if self.generation.get() == id => {
                self.collect_profile(memory);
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
                    self.watch_assets();
                    self.inspect()?;
                }
                Err(e) => self.status.set(format!("Could not load environment · {e}")),
            },
            Message::Imported(id, result) if id == self.request.get() => {
                let result = result.and_then(|new| {
                    match new {
                        Imported::Layer(layer) => self.studio.borrow_mut().add_layer(*layer),
                        Imported::Model(model) => self.studio.borrow_mut().import(*model),
                        Imported::Prefab(prefab) => self.studio.borrow_mut().insert_prefab(*prefab),
                    }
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
                    if let Some(project) = project {
                        self.iteration.disconnect();
                        self.build.console.disconnect();
                        *self.project.borrow_mut() = Some(project);
                    }
                    self.folded.borrow_mut().clear();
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
        let scene = self.views.scene_visible.get_val().then_some(state.settings);
        let game = self.views.game_visible.get_val().then(|| {
            self.transport
                .game
                .borrow()
                .settings()
                .unwrap_or_else(|| state.game_settings())
        });
        // Allow three irradiance sweeps before the stable TAA cycle starts.
        self.samples
            .set(settling([scene, game], self.profiler.sampling()));
        drop(state);
        self.publish();
    }
    pub fn publish(&self) {
        let generation = self.generation.get() + 1;
        self.generation.set(generation);
        if self.views.scene_visible.get_val() {
            self.scene.set(self.canvas(false, generation));
        }
        if self.views.game_visible.get_val() {
            self.views.game.set(self.canvas(true, generation));
        }
    }
    fn canvas(&self, game: bool, generation: u64) -> CanvasScene {
        let primary = game || !self.views.game_visible.get_val();
        let transport = self.transport.clone();
        let capture = self.profiler.sampling();
        let scale = if game {
            self.game_output().scale
        } else {
            self.studio.borrow().settings.scale
        };
        let studio = self.studio.clone();
        let tx = self.sender.clone();
        let bones = self.bones.get();
        let land = self.land.clone();
        let painting = self.painting();
        let tool = self.tool.get();
        let sample = self.timeline.get().preview;
        let active = self.gesture.get().and_then(|g| g.axis());
        let prefs = self.settings.values.get();
        CanvasScene::new(move |canvas, m| {
            let size =
                [m.width, m.height].map(|d| (d * m.scale_factor * scale).round().max(1.) as u32);
            let extent = glam::Vec2::new(m.width, m.height);
            if !game {
                studio.borrow_mut().prepare_view(size);
                crate::viewport::backdrop(canvas, &studio.borrow(), extent, prefs.grid);
            } else {
                transport
                    .game
                    .borrow()
                    .backdrop(canvas, extent.x.into(), extent.y.into());
            }
            let playback = transport.clone();
            let live = studio.clone();
            let tx = tx.clone();
            canvas.push_viewport(
                Rect::new(0., 0., m.width.into(), m.height.into()),
                size.into(),
                PatternSampling::Bilinear,
                move |ctx| {
                    if playback.editing.get_val() {
                        live.borrow_mut().progressive_materials = true;
                    }
                    let (image, stats) = match (game, playback.editing.get_val()) {
                        (false, true) => {
                            let mut studio = live.borrow_mut();
                            let image = if bones
                                && let Some(ik) = crate::timeline::skeleton::preview(&studio)
                            {
                                let originals = ik.map(|(i, _)| (i, studio.scene.pose(i)));
                                for (i, pose) in ik {
                                    studio.scene.set_pose(i, pose);
                                }
                                let result = studio.render(ctx, size);
                                for (i, pose) in originals {
                                    studio.scene.set_pose(i, pose);
                                }
                                studio.scene.update();
                                result?
                            } else if let Some((_, pose)) =
                                sample.filter(|(e, _)| studio.scene.entity(studio.selected) == *e)
                            {
                                // Evaluate the selected track for this recording only. Saving,
                                // picking and the next key always use the authored transform.
                                let i = studio.selected;
                                let old = studio.scene.pose(i);
                                studio.scene.set_pose(i, pose);
                                let result = studio.render(ctx, size);
                                studio.scene.set_pose(i, old);
                                studio.scene.update();
                                result?
                            } else {
                                studio.render(ctx, size)?
                            };
                            (image, studio.stats.clone())
                        }
                        (true, true) => live.borrow_mut().preview(ctx, size)?,
                        (true, false) => playback.game.borrow_mut().draw(ctx, size)?,
                        (false, false) => {
                            let studio = live.borrow();
                            playback.game.borrow_mut().draw_scene(
                                ctx,
                                size,
                                studio.camera,
                                studio.settings,
                            )?
                        }
                    };
                    // A compile never owns widgets. Wake only the view generation
                    // that requested it, including a paused split preview.
                    let pending =
                        playback.editing.get_val() && live.borrow().material_pending(game);
                    if pending && let Some(wake) = tx.get().cloned() {
                        ctx.after_material_warmup(move || {
                            let _ = wake.send(Message::MaterialsReady(generation));
                        });
                    }
                    let stats = if pending {
                        "Compiling material…".to_owned()
                    } else {
                        stats
                    };
                    // Deliver measurements after painting. No widget mutations
                    // or recursive rebuilds during Canvas recording.
                    if primary && let Some(tx) = tx.get() {
                        let _ = tx.send(Message::Frame(
                            generation,
                            stats,
                            if capture { ctx.memory_usage() } else { None },
                        ));
                    }
                    Ok(image)
                },
            );
            if transport.editing.get_val() {
                studio.borrow_mut().preview_ui(canvas, extent, game);
            }
            if !game && transport.editing.get_val() {
                crate::viewport::overlay(
                    canvas,
                    &studio.borrow(),
                    extent,
                    tool,
                    active,
                    prefs.compass,
                    sample.is_some() || painting,
                );
                if bones {
                    crate::timeline::skeleton::draw(canvas, &studio.borrow(), extent);
                }
                if painting {
                    crate::viewport::brush(canvas, &studio.borrow(), extent, &land);
                }
            } else if game && !transport.editing.get_val() {
                transport
                    .game
                    .borrow()
                    .overlay(canvas, [m.width as u32, m.height as u32]);
            }
            Ok(())
        })
    }
    pub fn rebuild(&self) -> Result<()> {
        self.watch_assets();
        self.view_bars()?;
        self.update_title();
        let index = self.studio.borrow().selected;
        self.select(index)
    }
    pub fn select(&self, index: usize) -> Result<()> {
        self.select_group(vec![index])
    }
    pub fn select_group(&self, indices: Vec<usize>) -> Result<()> {
        let index = indices[0];
        self.probe.set(Default::default());
        self.land.brush.set(None);
        self.land.stroke.borrow_mut().clear();
        self.selection.replace(indices);
        self.timeline.set(Default::default());
        self.studio.borrow_mut().selected = index;
        self.interface.set(Default::default());
        if self.studio.borrow().ui_selected() {
            self.tab.set(3);
            self.component
                .set(Some(tileink_runtime::editor::ui::path()));
        } else if self.tab.get() == 3 {
            self.tab.set(1);
        }
        self.inspector_tabs()?;
        {
            let s = self.studio.borrow();
            let name = crate::library::shorten(s.scene.name(index), 18);
            self.heading
                .set(format!("{name}   #{}", s.scene.object(index).id));
        }
        self.asset_page
            .set(self.studio.borrow().entity_asset(index) / 12);
        self.assets()?;
        self.reveal(index)?;
        self.navigate(|_| {});
        self.inspect()
    }
    pub fn create_menu(&self) -> Result<()> {
        self.hosted().create_menu_here()
    }
    fn create_menu_here(&self) -> Result<()> {
        let tree = &self.tree;
        tree.clear()?;
        self.caption(tree, State::new("Create entity".into()))?;
        for kind in tileink_runtime::editor::Kind::ALL {
            self.button(tree, kind.label(), false, move |p| {
                let result = p.studio.borrow_mut().create(kind, None);
                if let Err(e) = result {
                    p.status.set(e.to_string());
                    return Ok(());
                }
                p.tab.set(1);
                p.inspector_tabs()?;
                p.rebuild()
            })?;
        }
        self.button(tree, "Terrain", false, Self::make_terrain)?;
        if self.studio.borrow().prefab_path().is_some() {
            self.button(tree, "Apply to prefab", false, |p| {
                let result = p.studio.borrow_mut().publish_prefab();
                if let Err(e) = result {
                    p.status.set(e.to_string())
                }
                p.rebuild()
            })?;
        } else {
            self.button(tree, "Create prefab…", false, |p| {
                let mut dialog = rfd::FileDialog::new()
                    .set_file_name("Entity.tkprefab")
                    .add_filter("Prefab", &["tkprefab"]);
                if let Some(project) = p.project.borrow().as_ref() {
                    dialog = dialog.set_directory(&project.assets);
                }
                if let Some(file) = dialog.save_file() {
                    let result = p.studio.borrow_mut().create_prefab(&file);
                    if let Err(e) = result {
                        p.status.set(e.to_string())
                    }
                }
                p.rebuild()
            })?;
        }
        self.button(tree, "Insert prefab…", false, |p| {
            if let Some(file) = rfd::FileDialog::new()
                .add_filter("Prefab", &["tkprefab"])
                .pick_file()
            {
                p.open_path(file, true)
            } else {
                p.nodes()
            }
        })?;
        self.button(tree, "New scene", false, |p| {
            if p.may_discard() {
                let catalog = p.studio.borrow().scene.catalog().clone();
                p.request.set(p.request.get() + 1);
                if let Err(e) = p.studio.borrow_mut().replace_scene(Studio::blank(catalog)) {
                    p.status.set(e.to_string());
                    return Ok(());
                }
                return p.rebuild();
            }
            p.nodes()
        })?;
        self.button(tree, "Back", true, Self::nodes)
    }
    pub fn nodes(&self) -> Result<()> {
        self.hosted().nodes_here()
    }
    fn nodes_here(&self) -> Result<()> {
        let s = self.studio.borrow();
        let tree = &self.tree;
        tree.clear()?;
        *self.tree_rows.borrow_mut() = vec![(self.tree_root, None)];
        use crate::hierarchy::PAGE;
        let hits = self.visible_nodes(&s);
        let count = hits.len();
        let unit = if count == 1 { "entity" } else { "entities" };
        let chosen = self.selection.borrow();
        let caption = if chosen.len() > 1 {
            format!("{count} {unit}   ·   {} selected", chosen.len())
        } else {
            format!("{count} {unit}")
        };
        self.caption(tree, State::new(caption))?;
        let page = self.page.get().min(count.saturating_sub(1) / PAGE);
        self.page.set(page);
        let visible = s.effective_visibility();
        if hits.is_empty() {
            self.caption(tree, State::new("No matching objects".into()))?;
        }
        for row in hits.iter().skip(page * PAGE).take(PAGE) {
            let i = row.index;
            let label = crate::library::shorten(s.scene.name(i), 20 - row.depth.min(5) * 2);
            self.tree_item(row, label, visible[i], chosen.contains(&i))?;
        }
        if page > 0 {
            self.button(tree, "Previous", false, |p| {
                p.page.set(p.page.get() - 1);
                p.nodes()
            })?;
        }
        if (page + 1) * PAGE < count {
            self.button(tree, "Next", false, |p| {
                p.page.set(p.page.get() + 1);
                p.nodes()
            })?;
        }
        for warning in s.model.warnings.iter().take(1) {
            self.caption(tree, State::new(warning.clone()))?;
        }
        Ok(())
    }
}
