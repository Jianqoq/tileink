mod chrome;
mod commands;
mod controls;
mod inspector;
mod library;
mod panel;
mod preferences;
mod properties;
mod settings;
mod smoke;
mod status;
mod title;
mod transport;
mod viewport;
use anyhow::Result;
use gfx_ui::{
    app::{AppRunner, Window, WindowConfig, WindowFlags},
    build::{BuildContext, Widget, WidgetInit},
    elements::{CanvasScene, CanvasView, DynChildren, Rect, Text},
    layout::StyleExt,
    macros::{app, component},
    prelude::*,
    var::State,
};
use gfx_ui_shadcn::theme::{FONT_FAMILY, FONT_INTER};
use glam::Vec2;
use panel::Panel;
use std::{cell::RefCell, rc::Rc};
use tileink_runtime::editor::gizmo::{Gizmo, Tool};
use tileink_runtime::{editor::Loaded, studio::Studio};

#[component(hierarchy:root {
    header
    body {left {scene_head {scene_title history} hierarchy_tools tree divider asset_title assets} stage {toolbar {viewport_tools transport} view} right {inspect_title tabs inspector}}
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
    scene_title: Text,
    #[child]
    history: DynChildren,
    #[child]
    hierarchy_tools: DynChildren,
    #[child]
    tree: DynChildren,
    #[child]
    divider: Rect,
    #[child]
    asset_title: Text,
    #[child]
    assets: DynChildren,
    #[child]
    stage: Rect,
    #[child]
    toolbar: Rect,
    #[child]
    viewport_tools: DynChildren,
    #[child]
    transport: DynChildren,
    #[child]
    view: CanvasView,
    #[child]
    right: Rect,
    #[child]
    inspect_title: Text,
    #[child]
    tabs: DynChildren,
    #[child]
    inspector: DynChildren,
    #[child]
    settings_page: settings::SettingsPage,
    #[child]
    footer: Rect,
    #[child]
    output: Text,
    #[child]
    status: Text,
}
impl WidgetInit for Viewer {
    type Args<'a> = ();
    fn init(self: &mut Box<Self>, ctx: &mut BuildContext, _: ()) -> Result<()> {
        let theme = chrome::theme();
        let t = theme.tokens.get_val();
        let path = std::env::args_os()
            .skip(1)
            .find(|v| !v.to_string_lossy().starts_with("--"));
        let mut studio = match path {
            Some(file) => Loaded::open(file)?.activate(),
            None => Studio::default(),
        };
        for arg in std::env::args_os().skip(1) {
            if let Some(file) = arg.to_string_lossy().strip_prefix("--import=") {
                studio.import(tileink_runtime::editor::Import::read(file)?)?;
            }
        }
        let settings = Rc::new(settings::Settings::new(&self.settings_page));
        chrome::accent(&theme, settings.values.get().accent);
        let panel = Panel {
            settings,
            output: State::default(),
            transport: Rc::new(transport::Transport::new(self.transport.handle())),
            assets: self.assets.handle(),
            asset_page: Default::default(),
            studio: Rc::new(RefCell::new(studio)),
            theme,
            scene: State::new(CanvasScene::default()),
            status: State::new("Ready".to_owned()),
            file: State::new(String::new()),
            tree: self.tree.handle(),
            inspector: self.inspector.handle(),
            heading: State::new(String::new()),
            tabs: self.tabs.handle(),
            viewport_tools: self.viewport_tools.handle(),
            page: Default::default(),
            component: Default::default(),
            part: Default::default(),
            tab: Rc::new(std::cell::Cell::new(1)),
            tool: Default::default(),
            gesture: Default::default(),
            sender: Default::default(),
            generation: Default::default(),
            samples: Default::default(),
            request: Default::default(),
        };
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
        for (side, width) in [(&mut self.left, 240.), (&mut self.right, 348.)] {
            side.visible(&panel.transport.editing)
                .width(px(width))
                .flex_shrink(0.)
                .flex_direction(flex_column())
                .pad(px(13.))
                .gap(px(9.))
                .color(t.background)
                .clip_children(true);
        }
        self.scene_title
            .text("Hierarchy".to_owned())
            .font_size(14.)
            .weight(gfx_ui::text::TextWeight::MEDIUM)
            .family(FONT_FAMILY)
            .color(t.foreground);
        self.inspect_title
            .text(&panel.heading)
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
        panel.inspector_tabs()?;
        panel.transport_bar()?;
        self.inspect_title
            .semantics_handle()
            .set_name(&panel.heading);
        self.tree
            .flex_direction(flex_column())
            .gap(px(2.))
            .flex_grow(1.);
        self.divider.height(px(1.)).color(t.border);
        self.asset_title
            .text("Project assets".to_owned())
            .weight(gfx_ui::text::TextWeight::MEDIUM)
            .font_size(14.)
            .line_height(22.)
            .color(t.foreground)
            .family(FONT_FAMILY);
        self.assets
            .flex_direction(flex_column())
            .gap(px(4.))
            .flex_shrink(0.);
        self.inspector.flex_direction(flex_column()).gap(px(5.));
        self.stage
            .flex_direction(flex_column())
            .flex_grow(1.)
            .min_width(px(0.))
            .color(t.card)
            .clip_children(true);
        self.view
            .width(pct(100.))
            .flex_grow(1.)
            .min_height(px(0.))
            .scene(&panel.scene)
            .automation_id("viewport");
        let sender = panel.sender.clone();
        self.view.on_mounted(ctx, move |e| {
            let _ = sender.set(e.sender().clone());
            Ok(())
        });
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
        let picking = panel.clone();
        self.view
            .on_clicked(ctx, gfx_ui::input::MouseButton::Left, move |e| {
                if !picking.transport.editing.get_val() {
                    return Ok(());
                }
                let id = e.event.id;
                let (w, h) = e.size(id)?;
                if let Some((x, y)) = e.global_pos(id) {
                    let uv = Vec2::new((e.event.x - x) / w, (e.event.y - y) / h);
                    let hit = picking.studio.borrow_mut().pick(uv);
                    if let Some(i) = hit {
                        picking.select(i)?;
                    }
                }
                Ok(())
            });
        let begin = panel.clone();
        self.view.on_drag_started(ctx, move |e| {
            if !begin.transport.editing.get_val() {
                return Ok(());
            }
            let id = e.event.id;
            let (w, h) = e.size(id)?;
            if let Some((x, y)) = e.global_pos(id) {
                let start = Vec2::new(e.event.start_x - x, e.event.start_y - y);
                let op = Gizmo::new(&begin.studio.borrow(), begin.tool.get(), Vec2::new(w, h))
                    .and_then(|g| g.begin(start));
                begin.gesture.set(op);
            }
            Ok(())
        });
        let finish = panel.clone();
        self.view.on_drag_ended(ctx, move |e| {
            if let Some(op) = finish.gesture.take() {
                finish.navigate(|s| {
                    if !e.event.cancelled {
                        op.preview(s, Vec2::new(e.event.total_dx, e.event.total_dy));
                    }
                    op.finish(s, e.event.cancelled);
                });
                finish.update_title();
                finish.inspect()?;
            }
            Ok(())
        });
        let orbit = panel.clone();
        self.view.on_drag(ctx, move |e| {
            if !orbit.transport.editing.get_val() {
                return Ok(());
            }
            orbit.navigate(|s| {
                let delta = Vec2::new(e.event.dx, e.event.dy);
                if let Some(op) = orbit.gesture.get() {
                    op.preview(s, Vec2::new(e.event.total_dx, e.event.total_dy));
                } else if orbit.tool.get() == Tool::Pan {
                    s.camera.pan(
                        delta * orbit.settings.values.get().sensitivity(),
                        s.size[1] as f32,
                    );
                } else {
                    s.camera
                        .rotate(delta * orbit.settings.values.get().sensitivity());
                }
            });
            e.request_redraw();
            Ok(())
        });
        let zoom = panel.clone();
        self.view.on_wheel(ctx, move |e| {
            if !zoom.transport.editing.get_val() {
                return Ok(());
            }
            let dy = e.remaining_delta().1;
            e.consume_delta(0., dy);
            zoom.navigate(|s| {
                s.camera.zoom(if zoom.settings.values.get().invert {
                    -dy
                } else {
                    dy
                })
            });
            e.request_redraw();
            Ok(())
        });
        self.panel = Some(panel.clone());
        panel.rebuild()
    }
}
#[app(hierarchy:window,args:())]
struct ViewerApp {
    window: Window<Viewer>,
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
fn main() -> Result<()> {
    let mut window = Window::new(desktop_window()).load_fonts(&[FONT_INTER]);
    if std::env::args_os().any(|a| a == "--smoke") {
        use gfx_ui::automation::AutomationScenario;
        window = window.spawn_automation_test(
            1,
            AutomationScenario::new("viewer")
                .step("Orbit, zoom, edit, resize and inspect", smoke::exercise),
        );
    }
    AppRunner::new(ViewerApp { window })
        .on_close_requested(|app, _| Ok(app.may_close()))
        .on_message(|_: title::Close, app, _| {
            if app.may_close() {
                app.window.close();
            }
            Ok(())
        })
        .on_message(|msg: panel::Message, app, _| {
            if let Some(panel) = app.window.get_widget_mut().and_then(|w| w.panel.as_ref()) {
                panel.receive(msg)?;
            }
            Ok(())
        })
        .run(())
}
