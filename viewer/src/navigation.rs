//! Scene navigation works while observing a game. Picking and gizmos only edit
//! the authoring World while the simulation is stopped.
use crate::panel::Panel;
use gfx_ui::{
    build::{BuildContext, Widget},
    elements::CanvasView,
};
use glam::Vec2;
use tileink_runtime::editor::gizmo::{Gizmo, Tool};

use tileink_runtime::{
    editor::{gizmo::Gesture, ui::UiDrag},
    studio::Studio,
};
#[derive(Clone, Copy)]
pub enum Drag {
    Spatial(Gesture),
    Ui(UiDrag),
}
impl Drag {
    pub fn preview(self, s: &mut Studio, d: Vec2) {
        match self {
            Self::Spatial(g) => g.preview(s, d),
            Self::Ui(g) => g.preview(s, d),
        }
    }
    pub fn finish(self, s: &mut Studio, cancel: bool) {
        match self {
            Self::Spatial(g) => g.finish(s, cancel),
            Self::Ui(g) => g.finish(s, cancel),
        }
    }
    pub fn axis(self) -> Option<usize> {
        if let Self::Spatial(g) = self {
            Some(g.axis)
        } else {
            None
        }
    }
}

pub fn bind(view: &mut CanvasView, ctx: &mut BuildContext, panel: &Panel) {
    let picking = panel.clone();
    view.on_clicked(ctx, gfx_ui::input::MouseButton::Left, move |e| {
        if !picking.transport.editing.get_val() {
            return Ok(());
        }
        let id = e.event.id;
        let (w, h) = e.size(id)?;
        if let Some((x, y)) = e.global_pos(id) {
            let uv = Vec2::new((e.event.x - x) / w, (e.event.y - y) / h);
            if picking.painting() {
                picking.stroke_sample(uv);
                return picking.finish_stroke(false);
            }
            let hit = {
                let mut s = picking.studio.borrow_mut();
                let size = Vec2::new(w, h);
                s.pick_ui(uv * size, size, false)
                    .map(|(i, _)| i)
                    .or_else(|| s.pick(uv))
            };
            if let Some(i) = hit {
                picking.choose(i, e.event.modifiers)?;
            }
        }
        Ok(())
    });
    let begin = panel.clone();
    view.on_drag_started(ctx, move |e| {
        if !begin.transport.editing.get_val() {
            return Ok(());
        }
        let id = e.event.id;
        let (w, h) = e.size(id)?;
        if let Some((x, y)) = e.global_pos(id) {
            let start = Vec2::new(e.event.start_x - x, e.event.start_y - y);
            if begin.painting() {
                begin.land.stroke.borrow_mut().clear();
                begin.stroke_sample(start / Vec2::new(w, h));
                return Ok(());
            }
            let ui = begin.studio.borrow_mut().pick_ui(
                start,
                Vec2::new(w, h),
                begin.tool.get() == Tool::Scale,
            );
            if let Some((index, drag)) = ui {
                if begin.studio.borrow().selected != index {
                    begin.select(index)?;
                }
                begin.gesture.set(Some(Drag::Ui(drag)));
                return Ok(());
            }
            if begin.timeline.get().preview.is_some() || begin.studio.borrow().ui_selected() {
                return Ok(());
            }
            let op = Gizmo::new(&begin.studio.borrow(), begin.tool.get(), Vec2::new(w, h))
                .and_then(|g| g.begin(start));
            begin.gesture.set(op.map(Drag::Spatial));
        }
        Ok(())
    });
    let finish = panel.clone();
    view.on_drag_ended(ctx, move |e| {
        if !finish.land.stroke.borrow().is_empty() {
            return finish.finish_stroke(e.event.cancelled);
        }
        if let Some(op) = finish.gesture.take() {
            finish.navigate(|s| {
                if !e.event.cancelled {
                    op.preview(s, Vec2::new(e.event.total_dx, e.event.total_dy));
                }
                op.finish(s, e.event.cancelled);
            });
            finish.update_title();
            finish.try_compile()?;
            finish.inspect()?;
        }
        Ok(())
    });
    let orbit = panel.clone();
    view.on_drag(ctx, move |e| {
        if orbit.transport.editing.get_val() && orbit.painting() {
            let id = e.event.id;
            let (w, h) = e.size(id)?;
            if let Some((x, y)) = e.global_pos(id) {
                orbit.stroke_sample(Vec2::new((e.event.x - x) / w, (e.event.y - y) / h));
            }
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
    view.on_wheel(ctx, move |e| {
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
}
