//! Retained Bevy UI for the game canvas. The scene stores only components.
//! Each viewport lays them out independently at its actual display size.
mod layout;
mod paint;
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use bevy_transform::components::GlobalTransform;
use glam::{Vec2, Vec3};
pub use layout::Placement;
pub use paint::Fonts;
use std::{collections::HashMap, sync::Mutex};

/// Overlay children use anchors. Flow containers advance in sibling order.
#[derive(Clone, Copy, Debug, Default, Reflect, PartialEq, Eq)]
pub enum Flow {
    #[default]
    Overlay,
    Row,
    Column,
}

#[derive(Component, Reflect, Clone, Debug)]
#[reflect(Component)]
#[require(bevy_transform::components::Transform)]
pub struct UiNode {
    pub text: String,
    /// Nonempty actions turn this element into a button.
    pub action: String,
    pub enabled: bool,
    pub visible: bool,
    pub world_space: bool,
    pub pixels_per_unit: f32,
    pub anchor: [f32; 2],
    pub pivot: [f32; 2],
    pub offset: [f32; 2],
    pub size: [f32; 2],
    pub stretch: [f32; 2],
    pub children: Flow,
    pub padding: f32,
    pub gap: f32,
    pub order: i32,
    pub font: String,
    pub font_size: f32,
    pub foreground: [u8; 4],
    pub background: [u8; 4],
    pub radius: f32,
    /// Negative disables the fill. Zero through one draws a progress bar.
    pub progress: f32,
    pub accent: [u8; 4],
}
impl Default for UiNode {
    fn default() -> Self {
        Self {
            text: "Button".into(),
            action: "activate".into(),
            enabled: true,
            visible: true,
            world_space: false,
            pixels_per_unit: 100.,
            anchor: [0.5; 2],
            pivot: [0.5; 2],
            offset: [0.; 2],
            size: [176., 44.],
            stretch: [0.; 2],
            children: Flow::Overlay,
            padding: 6.,
            gap: 6.,
            order: 0,
            font: "Noto Sans".into(),
            font_size: 16.,
            foreground: [248, 251, 255, 255],
            background: [23, 44, 74, 238],
            radius: 9.,
            progress: -1.,
            accent: [31, 163, 156, 255],
        }
    }
}
impl UiNode {
    pub fn valid(&self) -> bool {
        self.anchor
            .iter()
            .chain(&self.pivot)
            .all(|v| (0.0..=1.0).contains(v))
            && self
                .offset
                .iter()
                .chain(&self.size)
                .all(|v| v.abs() <= 65536.)
            && self.stretch.iter().all(|v| (0.0..=1.0).contains(v))
            && [self.gap, self.padding, self.radius]
                .into_iter()
                .all(|v| (0.0..=8192.).contains(&v))
            && (1.0..=512.).contains(&self.font_size)
            && (0.01..=65536.).contains(&self.pixels_per_unit)
            && (-1.0..=1.0).contains(&self.progress)
    }
    pub fn label(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            action: String::new(),
            background: [0; 4],
            ..Default::default()
        }
    }
}
#[derive(Message, Clone, Debug, PartialEq, Eq)]
pub struct UiClick {
    pub entity: Entity,
    pub action: String,
}

struct Item {
    node: UiNode,
    world: Vec3,
    order: u32,
}
#[derive(Resource, Default)]
pub struct UiFrame {
    pub fonts: Fonts,
    nodes: HashMap<Entity, Item>,
    children: HashMap<Option<Entity>, Vec<Entity>>,
    // Hit test exactly the last painted game canvas. An observer view must
    // never replace this list, even with a different size or camera.
    presented: Mutex<Vec<Placement>>,
    hover: Option<Entity>,
    capture: Option<UiClick>,
}
type Elements<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static UiNode,
        &'static GlobalTransform,
        Option<&'static ChildOf>,
        Option<&'static crate::SceneObject>,
    ),
>;

pub(crate) fn extract(q: Elements, frame: Res<crate::RenderFrame>, mut ui: ResMut<UiFrame>) {
    let ui = &mut *ui;
    ui.nodes.clear();
    ui.children.clear();
    for (entity, node, t, p, object) in &q {
        let parent = p
            .map(ChildOf::parent)
            .filter(|p| q.contains(*p) && !node.world_space);
        if !node.visible
            || !node.valid()
            || object.is_some_and(|obj| {
                frame
                    .instances
                    .binary_search_by_key(&obj.id, |i| i.id)
                    .is_ok_and(|i| !frame.instances[i].visible)
            })
        {
            continue;
        }
        ui.nodes.insert(
            entity,
            Item {
                node: node.clone(),
                world: t.translation(),
                order: object.map_or(u32::MAX, |o| o.id),
            },
        );
        ui.children.entry(parent).or_default().push(entity);
    }
    for group in ui.children.values_mut() {
        group.sort_unstable_by_key(|e| {
            let item = &ui.nodes[e];
            (item.node.order, item.order, *e)
        });
    }
    if ui.capture.as_ref().is_some_and(|c| {
        !ui.nodes
            .get(&c.entity)
            .is_some_and(|i| i.node.enabled && i.node.action == c.action)
    }) {
        ui.cancel();
    }
}
impl UiFrame {
    pub fn cancel(&mut self) {
        self.capture = None;
        self.hover = None;
    }
    pub fn consumes_pointer(&self) -> bool {
        self.hover.is_some() || self.capture.is_some()
    }
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }
    pub fn hover(&mut self, position: Option<Vec2>) {
        self.hover = position.and_then(|p| {
            self.presented
                .get_mut()
                .unwrap()
                .iter()
                .rev()
                .find(|hit| {
                    hit.contains(p)
                        && self
                            .nodes
                            .get(&hit.entity)
                            .is_some_and(|item| item.node.enabled && !item.node.action.is_empty())
                })
                .map(|hit| hit.entity)
        });
        if position.is_none() {
            self.capture = None;
        }
    }
    /// Preserve press/release ordering even if both arrive in one update.
    pub fn button(&mut self, down: bool) -> Option<UiClick> {
        if down {
            self.capture = self.hover.and_then(|entity| {
                Some(UiClick {
                    entity,
                    action: self.nodes.get(&entity)?.node.action.clone(),
                })
            });
            return None;
        }
        self.capture
            .take()
            .filter(|click| Some(click.entity) == self.hover)
    }
}
