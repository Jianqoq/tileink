//! Native tools own their widget trees. The document, command history and
//! render targets stay in the primary window. Event handlers may outlive a
//! move, so resolve live handles at each refresh instead of storing a Panel.
use super::{Panel, TOOLS, monitors};
use crate::{Launch, ViewerApp};
use anyhow::{Context, Result};
use gfx_ui::{
    app::{App, AppVisitor, EventLoopHandle, PlatformWindowId, Window, WindowConfig, WindowFlags},
    build::{BuildContext, Widget, WidgetInit},
    elements::{DynChildren, DynChildrenHandle, Rect, Text},
    ids::ElementId,
    layout::StyleExt,
    macros::component,
    prelude::*,
    utils::async_executor::AsyncExecutor,
};
use gfx_ui_shadcn::{
    input::Input,
    scroll_area::{ScrollArea, ScrollAreaContext, ScrollAreaProps},
    theme::{FONT_FAMILY, FONT_INTER},
};

pub(crate) enum Action {
    Open(usize),
    Return(usize),
    Reset,
}

#[derive(Clone)]
struct Targets {
    rows: DynChildrenHandle,
    bar: Option<DynChildrenHandle>,
    scroll: ScrollAreaContext,
    root: ElementId,
}
#[derive(Default)]
pub(crate) struct Hosts {
    home: Option<[Targets; 3]>,
    windows: [Option<Targets>; 3],
}
impl Panel {
    pub(crate) fn register_home(&self) {
        self.dock.hosts.borrow_mut().home = Some([
            Targets {
                rows: self.tree.clone(),
                bar: None,
                scroll: self.tree_scroll.clone(),
                root: self.tree_root,
            },
            Targets {
                rows: self.inspector.clone(),
                bar: Some(self.tabs.clone()),
                scroll: self.scroll.clone(),
                root: self.tree_root,
            },
            Targets {
                rows: self.assets.clone(),
                bar: Some(self.asset_tabs.clone()),
                scroll: self.tree_scroll.clone(),
                root: self.tree_root,
            },
        ]);
    }
    pub(crate) fn hosted(&self) -> Self {
        let mut p = self.clone();
        let hosts = self.dock.hosts.borrow();
        if let Some(home) = &hosts.home {
            let [tree, inspect, assets] =
                std::array::from_fn(|i| hosts.windows[i].as_ref().unwrap_or(&home[i]));
            p.tree = tree.rows.clone();
            p.tree_root = tree.root;
            p.tree_scroll = tree.scroll.clone();
            p.inspector = inspect.rows.clone();
            p.tabs = inspect.bar.clone().unwrap();
            p.scroll = inspect.scroll.clone();
            p.assets = assets.rows.clone();
            p.asset_tabs = assets.bar.clone().unwrap();
        }
        p
    }
    fn refresh_tool(&self, i: usize) -> Result<()> {
        match i {
            0 => self.nodes(),
            1 => {
                self.inspector_tabs()?;
                self.draw_inspector()
            }
            _ => self.assets(),
        }
    }
}

#[component(hierarchy:root {header {title detail history commands} content {bar search rows}})]
pub(crate) struct Satellite {
    #[child]
    root: Rect,
    #[child]
    header: Rect,
    #[child]
    title: Text,
    #[child]
    detail: Text,
    #[child]
    history: DynChildren,
    #[child]
    commands: DynChildren,
    #[child]
    content: Rect,
    #[child]
    bar: DynChildren,
    #[child]
    search: Input,
    #[child]
    rows: ScrollArea,
}
impl WidgetInit for Satellite {
    type Args<'a> = (usize, Panel);
    fn init(self: &mut Box<Self>, ctx: &mut BuildContext, (i, p): Self::Args<'_>) -> Result<()> {
        let t = p.theme.tokens.get_val();
        let tool = TOOLS[i];
        self.root
            .width(pct(100.))
            .height(pct(100.))
            .pad(px(14.))
            .gap(px(12.))
            .flex_direction(flex_column())
            .color(t.background);
        self.header
            .flex_direction(flex_row())
            .align_items(align_center())
            .gap(px(8.))
            .flex_shrink(0.);
        self.title
            .text(tool.to_string())
            .color(t.foreground)
            .weight(gfx_ui::text::TextWeight::MEDIUM)
            .font_size(14.)
            .family(FONT_FAMILY);
        self.detail
            .flex_grow(1.)
            .min_width(px(0.))
            .font_size(12.)
            .color(t.muted_foreground)
            .family(FONT_FAMILY);
        if i == 1 {
            self.detail.text(&p.heading);
        }
        self.content
            .flex_grow(1.)
            .min_height(px(0.))
            .flex_direction(flex_column())
            .gap(px(9.))
            .visible(&p.transport.editing);
        for bar in [&mut self.history, &mut self.commands, &mut self.bar] {
            bar.flex_direction(flex_row())
                .align_items(align_center())
                .gap(px(3.))
                .flex_shrink(0.);
        }
        self.rows.configure(
            ctx,
            &p.theme,
            ScrollAreaProps {
                accessible_name: tool,
                ..Default::default()
            },
        )?;
        self.rows.flex_grow(1.).min_height(px(0.)).width(pct(100.));
        self.rows
            .content_mut()
            .width(pct(100.))
            .flex_direction(flex_column())
            .gap(px(if i == 1 { 5. } else { 3. }))
            .pad_right(px(12.))
            .pad_bottom(px(8.));
        self.history.visible(i == 0);
        self.search.visible(i == 0);
        if i == 0 {
            p.history_tools(&self.history.handle())?;
            p.hierarchy_tools(&self.bar.handle())?;
            p.search_box(&mut self.search, ctx)?;
        }
        p.button(&self.commands.handle(), "Dock panel", false, move |p| {
            p.sender
                .get()
                .context("no active workspace")?
                .send(Action::Return(i))?;
            Ok(())
        })?;
        p.dock.hosts.borrow_mut().windows[i] = Some(Targets {
            rows: self.rows.content().handle(),
            bar: Some(self.bar.handle()),
            scroll: self.rows.context(),
            root: self.header.id(),
        });
        p.refresh_tool(i)
    }
}
fn caption(i: usize) -> String {
    format!("{} · Tileink Studio", TOOLS[i])
}
impl App for ViewerApp {
    type Args<'a> = Launch;
    fn init(
        &mut self,
        event_loop: &EventLoopHandle,
        executor: &AsyncExecutor,
        launch: Launch,
    ) -> Result<()> {
        self.window.init(event_loop, executor, launch)?;
        let panel = self.primary()?;
        for i in 0..3 {
            if panel.dock.layout.borrow().external(i) {
                self.tools_action(Action::Open(i), event_loop, executor)?;
            }
        }
        Ok(())
    }
    fn visit<V: AppVisitor>(&mut self, v: &mut V) -> Result<()> {
        v.visit(&mut self.window)?;
        for tool in &mut self.tools {
            v.visit(tool)?;
        }
        Ok(())
    }
}
impl ViewerApp {
    fn primary(&mut self) -> Result<Panel> {
        self.window
            .get_widget_mut()
            .and_then(|v| v.panel.clone())
            .context("editor is closed")
    }
    fn restore_tool(&mut self, i: usize, p: &Panel) -> Result<()> {
        let mut layout = p.dock.layout.borrow().clone();
        layout.monitors[i] = monitors::capture(&caption(i)).or(layout.monitors[i]);
        layout.detach(i, false);
        p.dock.hosts.borrow_mut().windows[i] = None;
        self.tools[i].close();
        p.dock.commit(layout)?;
        p.refresh_tool(i)?;
        self.window.request_redraw();
        Ok(())
    }
    pub(crate) fn request_close(&mut self, id: PlatformWindowId) -> Result<bool> {
        if self.window.is_window_id(id) {
            if self.may_close() {
                self.shutdown()?;
            }
        } else if let Some(i) = self.tools.iter().position(|t| t.is_window_id(id)) {
            let p = self.primary()?;
            self.restore_tool(i, &p)?;
        }
        // Window lifetimes are managed here, including restoring docked content.
        Ok(false)
    }
    pub(crate) fn shutdown(&mut self) -> Result<()> {
        if let Ok(p) = self.primary() {
            let mut layout = p.dock.layout.borrow_mut();
            for (i, tool) in self.tools.iter_mut().enumerate() {
                if tool.is_open() {
                    layout.monitors[i] = monitors::capture(&caption(i)).or(layout.monitors[i]);
                    tool.close();
                }
            }
            if let Err(e) = layout.save() {
                tracing::warn!("workspace save failed: {e}");
            }
        }
        self.window.close();
        Ok(())
    }
    pub(crate) fn tools_action(
        &mut self,
        op: Action,
        event_loop: &EventLoopHandle,
        executor: &AsyncExecutor,
    ) -> Result<()> {
        let p = self.primary()?;
        match op {
            Action::Open(i) => {
                if self.tools[i].is_open() {
                    return Ok(());
                }
                let mut layout = p.dock.layout.borrow().clone();
                let mut cfg = WindowConfig {
                    title: caption(i),
                    min_width: if i == 2 { 480 } else { 340 },
                    min_height: 240,
                    logical_size: Some([(380, 660), (420, 700), (840, 400)][i]),
                    pixel_align: true,
                    default_font: Some(FONT_FAMILY),
                    flags: WindowFlags::RESIZABLE | WindowFlags::RETAIN,
                    ..Default::default()
                };
                if let Some([x, y, w, h]) = layout.monitors[i].filter(|r| monitors::visible(*r)) {
                    cfg.logical_size = None;
                    cfg.width = w as u32;
                    cfg.height = h as u32;
                    cfg.open_pos = Some((x, y));
                }
                let mut tool = Window::new(cfg).load_fonts(&[FONT_INTER]);
                if std::env::args_os().any(|s| s == "--smoke")
                    && std::env::args_os().any(|s| s == "--windows-test")
                {
                    tool = tool.spawn_automation_scenario(
                        100 + i,
                        gfx_ui::automation::AutomationScenario::new("detached")
                            .step("Redock native window", crate::smoke::satellite),
                    );
                }
                if let Err(e) = tool.open(event_loop, executor, (i, p.clone())) {
                    p.dock.hosts.borrow_mut().windows[i] = None;
                    p.status.set(format!("Could not open window · {e}"));
                    layout.detach(i, false);
                    p.refresh_tool(i)?;
                } else {
                    self.tools[i] = tool;
                    layout.detach(i, true);
                }
                p.dock.commit(layout)?;
                self.window.request_redraw();
                Ok(())
            }
            Action::Return(i) => self.restore_tool(i, &p),
            Action::Reset => {
                for i in 0..3 {
                    if self.tools[i].is_open() {
                        self.restore_tool(i, &p)?;
                    }
                }
                p.dock.reset()
            }
        }
    }
}
