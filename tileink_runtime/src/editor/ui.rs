//! Edit screen-space offsets or resize relative to a stable pivot. A drag
//! records one ECS change, including when a background import completes.
use crate::studio::Studio;
use bevy_ecs::{entity::Entity, world::WorldId};
use bevy_tileink::{
    RenderFrame,
    ui::{UiFrame, UiNode},
};
use glam::{Vec2, Vec3};
use tileink::{Canvas, scene3d::View};

pub(crate) const HIDE: &str = "tileink.hide";
pub(crate) const TOGGLE: &str = "tileink.toggle_children";

/// Only the simulation subscribes. Authored visibility survives Stop and replay.
pub(crate) fn builtins(
    mut clicks: bevy_ecs::prelude::MessageReader<bevy_tileink::ui::UiClick>,
    mut widgets: bevy_ecs::prelude::Query<&mut UiNode>,
    children: bevy_ecs::prelude::Query<&bevy_ecs::hierarchy::Children>,
) {
    for click in clicks.read() {
        match click.action.as_str() {
            HIDE => {
                if let Ok(mut node) = widgets.get_mut(click.entity) {
                    node.visible = false;
                }
            }
            TOGGLE => {
                if let Ok(group) = children.get(click.entity) {
                    for &id in group {
                        if let Ok(mut child) = widgets.get_mut(id) {
                            child.visible = !child.visible;
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

pub fn path() -> &'static str {
    <UiNode as bevy_reflect::TypePath>::type_path()
}

#[derive(Clone, Copy)]
pub struct UiDrag {
    id: (WorldId, Entity),
    offset: Vec2,
    size: Vec2,
    scale: f32,
    resize: bool,
}
impl Studio {
    pub fn ui_selected(&self) -> bool {
        self.scene
            .world()
            .get::<UiNode>(self.scene.entity(self.selected))
            .is_some()
    }
    pub fn preview_ui(&mut self, c: &mut Canvas, size: Vec2, game: bool) {
        self.scene.update();
        let world = self.scene.world();
        let ui = world.resource::<UiFrame>();
        if ui.is_empty() {
            return;
        }
        let frame = world.resource::<RenderFrame>();
        let camera = if game {
            frame.native_camera.unwrap_or_else(|| {
                self.game_view
                    .camera
                    .unwrap_or_else(|| {
                        crate::camera::Orbit::fit(self.bounds, size.x / size.y.max(1.))
                    })
                    .view(Vec3::Y)
            })
        } else {
            self.camera.view(Vec3::Y)
        };
        ui.preview(
            c,
            size,
            camera,
            (!game).then(|| self.scene.entity(self.selected)),
        );
    }
    pub fn pick_ui(&mut self, p: Vec2, size: Vec2, resize: bool) -> Option<(usize, UiDrag)> {
        self.scene.update();
        let world = self.scene.world();
        let camera: View = self.camera.view(Vec3::Y);
        let hit = world
            .resource::<UiFrame>()
            .layout(size, camera)
            .into_iter()
            .rev()
            .find(|r| r.contains(p))?;
        let node = world.get::<UiNode>(hit.entity)?;
        let index = self.scene.index_of(hit.entity)?;
        Some((
            index,
            UiDrag {
                id: (world.id(), hit.entity),
                scale: hit.scale,
                offset: node.offset.into(),
                size: node.size.into(),
                resize,
            },
        ))
    }
}
impl UiDrag {
    fn set(&self, s: &mut Studio, offset: Vec2, size: Vec2) {
        let (world, entity) = self.id;
        if s.scene.world().id() != world {
            return;
        }
        if let Some(mut node) = s.scene.app.world_mut().get_mut::<UiNode>(entity) {
            node.offset = offset.into();
            node.size = size.into();
            s.scene.extraction_dirty = true;
        }
    }
    pub fn preview(&self, s: &mut Studio, delta: Vec2) {
        if !delta.is_finite() {
            return;
        }
        let by = delta / self.scale;
        let limit = Vec2::splat(65536.);
        if self.resize {
            self.set(
                s,
                self.offset,
                (self.size + by).clamp(Vec2::splat(1.), limit),
            );
        } else {
            self.set(s, (self.offset + by).clamp(-limit, limit), self.size);
        }
    }
    pub fn finish(self, s: &mut Studio, cancel: bool) {
        let (world, entity) = self.id;
        if s.scene.world().id() != world {
            return;
        }
        let Some(node) = s.scene.world().get::<UiNode>(entity) else {
            return;
        };
        let offset = Vec2::from(node.offset);
        let size = Vec2::from(node.size);
        self.set(s, self.offset, self.size);
        if !cancel && (offset != self.offset || size != self.size) {
            s.edit(None, |s| self.set(s, offset, size));
        }
        s.scene.update();
    }
}
