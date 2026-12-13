mod controls;
mod panel;
mod smoke;
mod title;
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
use gfx_ui_shadcn::{
    style::Style,
    theme::{FONT_FAMILY, FONT_INTER, Mode, Theme},
};
use glam::Vec2;
use panel::Panel;
use std::{cell::RefCell, rc::Rc};
use tileink_viewer::{asset::Model, studio::Studio};

#[component(hierarchy:root {
    header
    body {left {scene_title tree} stage {view} right {inspect_title inspector}}
    footer {hint status}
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
    scene_title: Text,
    #[child]
    tree: DynChildren,
    #[child]
    stage: Rect,
    #[child]
    view: CanvasView,
    #[child]
    right: Rect,
    #[child]
    inspect_title: Text,
    #[child]
    inspector: DynChildren,
    #[child]
    footer: Rect,
    #[child]
    hint: Text,
    #[child]
    status: Text,
}
impl WidgetInit for Viewer {
    type Args<'a> = ();
    fn init(self: &mut Box<Self>, ctx: &mut BuildContext, _: ()) -> Result<()> {
        let theme = Theme::new(Mode::Dark, Style::Nova);
        let t = theme.tokens.get_val();
        let path = std::env::args_os()
            .skip(1)
            .find(|v| !v.to_string_lossy().starts_with("--"));
        let studio = match path {
            Some(file) => Studio::new(Model::load(file)?),
            None => Studio::default(),
        };
        let panel = Panel {
            studio: Rc::new(RefCell::new(studio)),
            theme,
            scene: State::new(CanvasScene::default()),
            status: State::new("Ready".to_owned()),
            file: State::new(String::new()),
            tree: self.tree.handle(),
            inspector: self.inspector.handle(),
            page: Default::default(),
            tab: Default::default(),
            pan: Default::default(),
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
        self.body
            .flex_direction(flex_row())
            .flex_grow(1.)
            .min_height(px(0.))
            .gap(px(1.));
        for (side, width) in [(&mut self.left, 216.), (&mut self.right, 274.)] {
            side.width(px(width))
                .flex_shrink(0.)
                .flex_direction(flex_column())
                .pad(px(16.))
                .gap(px(14.))
                .color(t.background)
                .clip_children(true);
        }
        self.scene_title
            .text("Scene".to_owned())
            .font_size(15.)
            .family(FONT_FAMILY)
            .color(t.foreground);
        self.inspect_title
            .text("Inspector".to_owned())
            .font_size(15.)
            .family(FONT_FAMILY)
            .color(t.foreground);
        self.tree.flex_direction(flex_column()).gap(px(5.));
        self.inspector.flex_direction(flex_column()).gap(px(9.));
        self.stage
            .flex_grow(1.)
            .min_width(px(0.))
            .color(gfx_ui::Color::rgb(36, 39, 44))
            .clip_children(true);
        self.view
            .width(pct(100.))
            .height(pct(100.))
            .scene(&panel.scene)
            .automation_id("viewport");
        let sender = panel.sender.clone();
        self.view.on_mounted(ctx, move |e| {
            let _ = sender.set(e.sender().clone());
            Ok(())
        });
        self.footer
            .flex_direction(flex_row())
            .align_items(align_center())
            .gap(px(14.))
            .pad(px(10.))
            .color(t.background);
        self.hint
            .text("  Drag to orbit    ·    Wheel to zoom    ·    Pan to move".to_owned())
            .flex_grow(1.)
            .font_size(12.)
            .family(FONT_FAMILY)
            .color(t.muted_foreground);
        self.status
            .text(&panel.status)
            .font_size(12.)
            .line_height(18.)
            .family(FONT_FAMILY)
            .color(t.foreground)
            .automation_id("stats");
        self.status.semantics_handle().set_name(&panel.status);
        let orbit = panel.clone();
        self.view.on_drag(ctx, move |e| {
            orbit.navigate(|s| {
                let delta = Vec2::new(e.event.dx, e.event.dy);
                if orbit.pan.get() {
                    s.camera.pan(delta, s.size[1] as f32);
                } else {
                    s.camera.rotate(delta);
                }
            });
            e.request_redraw();
            Ok(())
        });
        let zoom = panel.clone();
        self.view.on_wheel(ctx, move |e| {
            let dy = e.remaining_delta().1;
            e.consume_delta(0., dy);
            zoom.navigate(|s| s.camera.zoom(dy));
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
fn main() -> Result<()> {
    let mut window = Window::new(WindowConfig {
        title: "Tileink Studio".into(),
        logical_size: Some((1320, 840)),
        min_width: 1024,
        min_height: 680,
        pixel_align: false,
        default_font: Some(FONT_FAMILY),
        flags: WindowFlags::default()
            | WindowFlags::OPEN_ON_START
            | WindowFlags::HIDE_TITLE_BAR
            | WindowFlags::RESIZABLE
            | WindowFlags::RETAIN,
        ..Default::default()
    })
    .load_fonts(&[FONT_INTER]);
    if std::env::args_os().any(|a| a == "--smoke") {
        use gfx_ui::automation::AutomationScenario;
        window = window.spawn_automation_test(
            1,
            AutomationScenario::new("viewer")
                .step("Orbit, zoom, edit, resize and inspect", smoke::exercise),
        );
    }
    AppRunner::new(ViewerApp { window })
        .on_message(|_: title::Close, app, _| {
            app.window.close();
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
