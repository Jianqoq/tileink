//! Scene navigation works while observing a game. Picking and gizmos only edit
//! the authoring World while the simulation is stopped.
use crate::panel::Panel;
use gfx_ui::{
    build::{BuildContext, Widget},
    elements::CanvasView,
};
use glam::Vec2;
use tileink_runtime::editor::gizmo::{Gizmo, Tool};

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
            let hit = picking.studio.borrow_mut().pick(uv);
            if let Some(i) = hit {
                picking.select(i)?;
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
            let op = Gizmo::new(&begin.studio.borrow(), begin.tool.get(), Vec2::new(w, h))
                .and_then(|g| g.begin(start));
            begin.gesture.set(op);
        }
        Ok(())
    });
    let finish = panel.clone();
    view.on_drag_ended(ctx, move |e| {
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
