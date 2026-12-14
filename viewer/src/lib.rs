mod browser;
mod chrome;
mod console;
mod dock;
mod iteration;
mod project;
use tileink_runtime::project::{GameProject, Project};
mod commands;
mod controls;
mod hierarchy;
mod input;
mod inspector;
mod interface;
mod library;
mod material;
pub mod offline;
mod panel;
mod preferences;
mod profiler;
mod properties;
mod routes;
mod selection;
mod settings;
mod smoke;
mod status;
mod terrain;
mod timeline;
mod title;
mod transport;
mod viewport;
mod views;
use anyhow::Result;
use gfx_ui::{
    app::{AppRunner, Window, WindowConfig, WindowFlags},
    build::{BuildContext, Widget, WidgetInit},
    elements::{CanvasScene, CanvasView, DynChildren, Rect, Text},
    layout::StyleExt,
    macros::component,
    prelude::*,
    var::State,
};
use gfx_ui_shadcn::theme::{FONT_FAMILY, FONT_INTER};
use panel::Panel;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
mod navigation;
use tileink_runtime::{editor::Loaded, studio::Studio};

#[component(hierarchy:root {
    header
    body {stage {toolbar {viewport_tools transport} panes {scene_pane {scene_bar view} game_pane {game_bar game}} perf {perf_tools perf_plot {perf_names perf_graph perf_cpu perf_gpu perf_draws} perf_stats}} left {scene_head {scene_title history tree_buttons} hierarchy_tools search tree tree_grip} right {inspect_head {inspect_title inspect_object inspect_buttons} tabs inspector inspect_grip} shelf {asset_head {asset_title asset_tabs asset_buttons} assets asset_grip} guide}
    build_panel {build_actions build_output command_input}
    footer {output status}
    settings_page
})]
struct Viewer {
    #[default(None)]
    panel: Option<Panel>,
    #[child]
    root: Rect,
    #[child]
    header: title::TitleBar,
    #[child]
    body: Rect,
    #[child]
    left: Rect,
    #[child]
    scene_head: Rect,
    #[child]
    tree_buttons: DynChildren,
    #[child]
    inspect_buttons: DynChildren,
    #[child]
    asset_buttons: DynChildren,
    #[child]
    guide: Rect,
    #[child]
    scene_title: Text,
    #[child]
    history: DynChildren,
    #[child]
    hierarchy_tools: DynChildren,
    #[child]
    search: gfx_ui_shadcn::input::Input,
    #[child]
    tree: gfx_ui_shadcn::scroll_area::ScrollArea,
    #[child]
    tree_grip: Rect,
    #[child]
    inspect_grip: Rect,
    #[child]
    asset_grip: Rect,
    #[child]
    shelf: Rect,
    #[child]
    asset_head: Rect,
    #[child]
    asset_tabs: DynChildren,
    #[child]
    asset_title: Text,
    #[child]
    assets: gfx_ui_shadcn::scroll_area::ScrollArea,
    #[child]
    stage: Rect,
    #[child]
    toolbar: Rect,
    #[child]
    viewport_tools: DynChildren,
    #[child]
    transport: DynChildren,
    #[child]
    panes: Rect,
    #[child]
    scene_pane: Rect,
    #[child]
    scene_bar: DynChildren,
    #[child]
    view: CanvasView,
    #[child]
    game_pane: Rect,
    #[child]
    game_bar: DynChildren,
    #[child]
    game: CanvasView,
    #[child]
    right: Rect,
    #[child]
    inspect_head: Rect,
    #[child]
    inspect_title: Text,
    #[child]
    inspect_object: Text,
    #[child]
    tabs: DynChildren,
    #[child]
    inspector: gfx_ui_shadcn::scroll_area::ScrollArea,
    #[child]
    settings_page: settings::SettingsPage,
    #[child]
    build_panel: Rect,
    #[child]
    build_actions: DynChildren,
    #[child]
    build_output: Text,
    #[child]
    command_input: gfx_ui_shadcn::input::Input,
    #[child]
    perf: Rect,
    #[child]
    perf_tools: DynChildren,
    #[child]
    perf_plot: Rect,
    #[child]
    perf_names: Text,
    #[child]
    perf_graph: CanvasView,
    #[child]
    perf_cpu: Text,
    #[child]
    perf_gpu: Text,
    #[child]
    perf_draws: Text,
    #[child]
    perf_stats: Text,
    #[child]
    footer: Rect,
    #[child]
    output: Text,
    #[child]
    status: Text,
}
impl WidgetInit for Viewer {
    type Args<'a> = Launch;
    fn init(self: &mut Box<Self>, ctx: &mut BuildContext, launch: Launch) -> Result<()> {
        let theme = chrome::theme();
        let t = theme.tokens.get_val();
        let Launch {
            project,
            mut studio,
            typed,
        } = launch;
        for arg in std::env::args_os().skip(1) {
            if let Some(file) = arg.to_string_lossy().strip_prefix("--import=") {
                studio.import(tileink_runtime::editor::Import::read(file)?)?;
            }
        }
        let settings = Rc::new(settings::Settings::new(&self.settings_page));
        chrome::accent(&theme, settings.values.get().accent);
        self.inspector.configure(
            ctx,
            &theme,
            gfx_ui_shadcn::scroll_area::ScrollAreaProps {
                accessible_name: "Inspector properties",
                ..Default::default()
            },
        )?;
        for (area, label) in [
            (&mut self.tree, "Scene objects"),
            (&mut self.assets, "Asset browser"),
        ] {
            area.configure(
                ctx,
                &theme,
                gfx_ui_shadcn::scroll_area::ScrollAreaProps {
                    accessible_name: label,
                    ..Default::default()
                },
            )?;
            area.flex_grow(1.).min_height(px(0.)).width(pct(100.));
            area.content_mut()
                .width(pct(100.))
                .flex_direction(flex_column())
                .gap(px(3.))
                .pad_right(px(6.))
                .pad_bottom(px(6.));
        }
        let panel = Panel {
            probe: Default::default(),
            bones: Default::default(),
            land: Default::default(),
            graph: Default::default(),
            baking: Default::default(),
            tracing: Default::default(),
            path_samples: Rc::new(Cell::new(32)),
            path_bounces: Rc::new(Cell::new(6)),
            profiler: Rc::new(profiler::Profiler::new(self.perf_tools.handle())),
            dock: Default::default(),
            views: Rc::new(views::Views::new(
                self.scene_bar.handle(),
                self.game_bar.handle(),
            )),
            browser: Rc::new(browser::Browser::new(self.view.id())),
            iteration: Rc::new(iteration::Iteration::new(
                project.as_ref().filter(|_| typed),
            )),
            project: Rc::new(RefCell::new(project)),
            build: Rc::new(project::Build::default()),
            settings,
            output: State::default(),
            transport: Rc::new(transport::Transport::new(self.transport.handle())),
            assets: self.assets.content().handle(),
            asset_tabs: self.asset_tabs.handle(),
            asset_page: Default::default(),
            studio: Rc::new(RefCell::new(studio)),
            theme,
            scene: State::new(CanvasScene::default()),
            status: State::new("Ready".to_owned()),
            file: State::new(String::new()),
            query: Default::default(),
            selection: Default::default(),
            tree: self.tree.content().handle(),
            folded: Default::default(),
            tree_scroll: self.tree.context(),
            tree_rows: Default::default(),
            tree_root: self.scene_head.id(),
            inspector: self.inspector.content().handle(),
            scroll: self.inspector.context(),
            interface: Default::default(),
            inspect_pending: Default::default(),
            heading: State::new(String::new()),
            tabs: self.tabs.handle(),
            viewport_tools: self.viewport_tools.handle(),
            page: Default::default(),
            component: Default::default(),
            timeline: Default::default(),
            game_effects: Default::default(),
            render_page: Default::default(),
            tab: Rc::new(std::cell::Cell::new(1)),
            tool: Default::default(),
            gesture: Default::default(),
            sender: Default::default(),
            generation: Default::default(),
            samples: Default::default(),
            request: Default::default(),
        };
        panel.register_home();
        panel.tool_tabs(0, &mut self.tree_buttons)?;
        panel.tool_tabs(1, &mut self.inspect_buttons)?;
        panel.tool_tabs(2, &mut self.asset_buttons)?;
        self.root
            .width(pct(100.))
            .height(pct(100.))
            .flex_direction(flex_column())
            .gap(px(1.))
            .color(t.border);
        self.header.configure(ctx, &panel)?;
        panel.shortcuts(&self.root, ctx)?;
        self.scene_head
            .flex_direction(flex_row())
            .align_items(align_center())
            .justify_content(justify_space_between());
        self.history.flex_direction(flex_row()).gap(px(2.));
        panel.history_tools(&self.history.handle())?;
        self.settings_page.configure(ctx, &panel)?;
        self.body
            .visible(&panel.settings.workspace)
            .flex_direction(flex_row())
            .flex_grow(1.)
            .min_height(px(0.))
            .gap(px(1.));
        panel.dock.bind(
            ctx,
            &mut self.body,
            &mut self.stage,
            &mut self.guide,
            [
                (&mut self.left, &mut self.scene_title, &mut self.tree_grip),
                (
                    &mut self.right,
                    &mut self.inspect_title,
                    &mut self.inspect_grip,
                ),
                (&mut self.shelf, &mut self.asset_title, &mut self.asset_grip),
            ],
        );
        for side in [&mut self.left, &mut self.right, &mut self.shelf] {
            side.flex_shrink(0.)
                .flex_direction(flex_column())
                .pad(px(13.))
                .gap(px(9.))
                .color(t.background)
                .clip_children(true);
        }
        self.scene_title
            .automation_id("hierarchy-drag")
            .text("Hierarchy".to_owned())
            .font_size(14.)
            .weight(gfx_ui::text::TextWeight::MEDIUM)
            .family(FONT_FAMILY)
            .color(t.foreground);
        self.inspect_head
            .flex_direction(flex_row())
            .align_items(align_center())
            .height(px(28.))
            .flex_shrink(0.);
        self.inspect_object
            .min_width(px(0.))
            .pad_right(px(5.))
            .text(&panel.heading)
            .font_size(12.)
            .line_height(18.)
            .family(FONT_FAMILY)
            .color(t.muted_foreground);
        self.inspect_object
            .set_pointer_events(gfx_ui::interaction::PointerEvents::None);
        self.inspect_title
            .text("Inspector".to_owned())
            .flex_grow(1.)
            .automation_id("selection")
            .font_size(14.)
            .weight(gfx_ui::text::TextWeight::MEDIUM)
            .family(FONT_FAMILY)
            .color(t.foreground);
        for bar in [
            &mut self.hierarchy_tools,
            &mut self.tabs,
            &mut self.viewport_tools,
            &mut self.transport,
        ] {
            bar.flex_direction(flex_row())
                .align_items(align_center())
                .gap(px(3.))
                .flex_shrink(0.);
        }
        self.toolbar
            .pad(px(6.))
            .flex_direction(flex_row())
            .align_items(align_center())
            .justify_content(justify_space_between())
            .flex_shrink(0.);
        panel.hierarchy_tools(&self.hierarchy_tools.handle())?;
        panel.search_box(&mut self.search, ctx)?;
        panel.inspector_tabs()?;
        self.bind_profiler(ctx, &panel);
        panel.transport_bar()?;
        self.inspect_title
            .semantics_handle()
            .set_name(&panel.heading);
        self.asset_head
            .flex_direction(flex_row())
            .align_items(align_center())
            .gap(px(10.))
            .flex_shrink(0.)
            .clip_children(true);
        self.asset_title.flex_shrink(0.);
        self.asset_title
            .text("Assets".to_owned())
            .weight(gfx_ui::text::TextWeight::MEDIUM)
            .font_size(14.)
            .line_height(22.)
            .color(t.foreground)
            .family(FONT_FAMILY)
            .automation_id("assets-drag");
        self.asset_tabs
            .flex_direction(flex_row())
            .gap(px(2.))
            .flex_grow(1.)
            .min_width(px(0.))
            .clip_children(true);
        self.inspector
            .flex_grow(1.)
            .min_height(px(0.))
            .width(pct(100.));
        self.inspector
            .content_mut()
            .width(pct(100.))
            .flex_direction(flex_column())
            .gap(px(5.))
            .pad_right(px(12.))
            .pad_bottom(px(8.));
        self.stage
            .flex_direction(flex_column())
            .flex_grow(1.)
            .min_width(px(0.))
            .color(t.card)
            .clip_children(true);
        self.panes
            .flex_direction(flex_row())
            .flex_grow(1.)
            .min_height(px(0.))
            .gap(px(1.))
            .color(t.border);
        for (pane, visible) in [
            (&mut self.scene_pane, &panel.views.scene_visible),
            (&mut self.game_pane, &panel.views.game_visible),
        ] {
            pane.visible(visible)
                .width(px(0.))
                .min_width(px(0.))
                .flex_grow(1.)
                .flex_direction(flex_column())
                .clip_children(true)
                .color(t.background);
        }
        for bar in [&mut self.scene_bar, &mut self.game_bar] {
            bar.visible(&panel.views.split)
                .flex_shrink(0.)
                .height(px(36.))
                .pad_left(px(6.))
                .align_items(align_center())
                .flex_direction(flex_row())
                .gap(px(3.));
        }
        self.game
            .width(pct(100.))
            .flex_grow(1.)
            .min_height(px(0.))
            .scene(&panel.views.game)
            .automation_id("game-viewport");
        self.view
            .width(pct(100.))
            .flex_grow(1.)
            .min_height(px(0.))
            .scene(&panel.scene)
            .automation_id("viewport");
        let mounted = panel.clone();
        self.view.on_mounted(ctx, move |e| {
            let _ = mounted.sender.set(e.sender().clone());
            console::capture(e.sender().clone());
            mounted.watch_assets();
            mounted.watch_code()?;
            Ok(())
        });
        self.build_panel
            .visible(&panel.build.open)
            .height(px(204.))
            .flex_shrink(0.)
            .flex_direction(flex_column())
            .pad(px(8.))
            .gap(px(4.))
            .color(t.background)
            .clip_children(true);
        self.build_actions
            .flex_direction(flex_row())
            .align_items(align_center())
            .gap(px(6.));
        panel.build_actions(&self.build_actions.handle())?;
        self.build_output
            .text(&panel.build.console.tail)
            .font_size(12.)
            .line_height(17.)
            .family(FONT_FAMILY)
            .color(t.foreground)
            .automation_id("build-log");
        self.build_output
            .semantics_handle()
            .set_name(&panel.build.console.tail);
        self.build_output.selectable(ctx)?;
        panel.bind_terminal(ctx, &mut self.command_input)?;
        self.footer
            .visible(&panel.settings.workspace)
            .flex_direction(flex_row())
            .align_items(align_center())
            .gap(px(14.))
            .pad(px(5.))
            .color(t.background);
        self.output
            .text(&panel.output)
            .automation_id("view-output")
            .flex_grow(1.)
            .font_size(12.)
            .family(FONT_FAMILY)
            .color(t.muted_foreground);
        self.output.semantics_handle().set_name(&panel.output);
        self.status
            .text(&panel.status)
            .font_size(12.)
            .line_height(18.)
            .family(FONT_FAMILY)
            .color(t.foreground)
            .automation_id("stats");
        self.status.semantics_handle().set_name(&panel.status);
        input::bind(&mut self.game, ctx, &panel);
        navigation::bind(&mut self.view, ctx, &panel);
        self.panel = Some(panel.clone());
        panel.rebuild()
    }
}
struct Launch {
    typed: bool,
    project: Option<Project>,
    studio: Studio,
}
struct ViewerApp {
    window: Window<Viewer>,
    tools: [Window<dock::Satellite>; 3],
}
impl ViewerApp {
    fn may_close(&mut self) -> bool {
        self.window
            .get_widget_mut()
            .and_then(|w| w.panel.as_ref())
            .is_none_or(Panel::may_discard)
    }
}
fn desktop_window() -> WindowConfig {
    WindowConfig {
        title: "Tileink Studio · Bevy Scene Editor".into(),
        // Only the 3D host needs optional Vulkan features at device creation.
        // Detached inspector and utility windows keep the UI-only default.
        device_features: Some(gfx_ui::app::DeviceFeatures {
            ray_queries: true,
            denoising: true,
            ray_reconstruction: true,
        }),
        logical_size: Some((1440, 884)),
        min_width: 1120,
        min_height: 712,
        // Keep glyph origins on the physical grid, including nested controls.
        pixel_align: true,
        default_font: Some(FONT_FAMILY),
        flags: WindowFlags::default()
            | WindowFlags::OPEN_ON_START
            | WindowFlags::HIDE_TITLE_BAR
            | WindowFlags::RESIZABLE
            | WindowFlags::RETAIN,
        ..Default::default()
    }
}
#[test]
fn native_text_uses_physical_pixel_alignment() {
    assert!(desktop_window().pixel_align);
}
#[test]
fn only_the_studio_viewport_requests_lighting_features() {
    let request = desktop_window().device_features.unwrap();
    assert!(request.ray_queries && request.denoising && request.ray_reconstruction);
    assert_eq!(WindowConfig::default().device_features, None);
}
/// Entry point used by the generated, project-specific editor binary.
pub fn run_project<G: GameProject>(project: Project) -> Result<()> {
    #[cfg(windows)]
    if iteration::launch::bootstrap(&project.root)? {
        return Ok(());
    }
    let studio = if let Some(path) = iteration::resume_path() {
        Studio::resume(&path, Project::catalog::<G>()?)?
    } else {
        project.load::<G>()?.activate()
    };
    launch(Launch {
        studio,
        project: Some(project),
        typed: true,
    })
}

pub fn run() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    if std::env::args_os()
        .nth(1)
        .is_some_and(|v| v == "--export-game")
    {
        let root = args
            .nth(1)
            .ok_or_else(|| anyhow::anyhow!("expected project"))?;
        let path = args
            .next()
            .ok_or_else(|| anyhow::anyhow!("expected output directory"))?;
        let exe = project::export(&Project::open(root)?, std::path::Path::new(&path), None)?;
        println!("Exported {}", exe.display());
        return Ok(());
    }
    let path = args.find(|v| !v.to_string_lossy().starts_with("--"));
    if std::env::args_os().any(|v| v == "--new-project") {
        Project::create(path.ok_or_else(|| anyhow::anyhow!("specify a new project directory"))?)?;
        return Ok(());
    }
    let mut project = None;
    let studio = match path.map(std::path::PathBuf::from) {
        Some(p) if p.is_dir() || p.extension().is_some_and(|s| s == "tkproject") => {
            let game = Project::open(p)?;
            let studio = Loaded::open(&game.scene)?.activate();
            project = Some(game);
            studio
        }
        Some(file) => Loaded::open(file)?.activate(),
        None => Studio::default(),
    };
    launch(Launch {
        project,
        studio,
        typed: false,
    })
}
fn launch(start: Launch) -> Result<()> {
    let mut window = Window::new(desktop_window()).load_fonts(&[FONT_INTER]);
    if std::env::args_os().any(|a| a == "--smoke") {
        use gfx_ui::automation::AutomationScenario;
        window = window.spawn_automation_test(
            1,
            AutomationScenario::new("viewer")
                .step("Orbit, zoom, edit, resize and inspect", smoke::exercise),
        );
    }
    AppRunner::new(ViewerApp {
        window,
        tools: std::array::from_fn(|_| Window::new(WindowConfig::default())),
    })
    .on_close_requested(|app, id| app.request_close(id))
    .on_message(|op: dock::Action, app, ctx| {
        app.tools_action(op, ctx.event_loop(), ctx.async_executor())
    })
    .on_message(|_: title::Close, app, _| {
        if app.may_close() {
            app.shutdown()?;
        }
        Ok(())
    })
    .on_message(|msg: console::Event, app, _| {
        if let Some(p) = app.window.get_widget_mut().and_then(|w| w.panel.as_ref()) {
            p.console_event(msg);
        }
        Ok(())
    })
    .on_message(|msg: iteration::Event, app, _| {
        if let Some(p) = app.window.get_widget_mut().and_then(|w| w.panel.as_ref())
            && p.iterate(msg)?
        {
            app.shutdown()?;
        }
        Ok(())
    })
    .on_message(|msg: panel::Message, app, _| {
        if let Some(panel) = app.window.get_widget_mut().and_then(|w| w.panel.as_ref()) {
            panel.receive(msg)?;
        }
        Ok(())
    })
    .run(start)
}
