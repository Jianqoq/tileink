//! Extraction runs once after hierarchy propagation. A frame owns only
//! values, never World references, window handles or GPU allocations.
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use bevy_transform::components::GlobalTransform;
use glam::{Mat4, Vec3};
use std::collections::HashMap;
use tileink::scene3d::pbr::Light;

#[derive(Component, Clone, Copy, Debug)]
#[require(bevy_transform::components::Transform)]
pub struct SceneObject {
    /// Unique, nonzero motion identity in this scene.
    pub id: u32,
    /// Node in the currently bound model.
    pub source: usize,
    pub visible: bool,
}
/// Assign a scene material to this instance only. Source mesh slots and
/// other placements continue to use their authored variant.
#[derive(Component, Clone, Copy, Debug)]
pub struct MaterialOverride(pub usize);
/// A local emitter follows the host's propagated world position.
#[derive(Component, Reflect)]
#[reflect(Component)]
#[type_path = "tileink_viewer::editor::components"]
pub struct PointEmitter {
    pub enabled: bool,
    pub color: [f32; 3],
    pub intensity: f32,
    pub range: f32,
}
impl Default for PointEmitter {
    fn default() -> Self {
        Self {
            enabled: true,
            color: [1., 0.84, 0.64],
            intensity: 3.,
            range: 8.,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Instance {
    pub motion_key: u32,
    pub material: Option<usize>,
    pub id: u32,
    pub source: usize,
    pub world: Mat4,
    pub visible: bool,
}
#[derive(Resource, Default)]
pub struct RenderFrame {
    pub baked: Option<std::sync::Arc<crate::settings::Baked>>,
    /// Shared extraction clock. Additional camera draws must not advance animation LOD.
    pub revision: u64,
    pub poses: HashMap<u32, tileink::scene3d::deform::Pose>,
    pub native_model: Option<crate::asset::SharedModel>,
    pub native_camera: Option<tileink::scene3d::View>,
    pub instances: Vec<Instance>,
    pub lights: Vec<Light>,
    pub camera: Option<crate::camera::Orbit>,
}
/// Persistent IDs order documents. Temporal identities additionally track
/// Bevy entity generations, source changes and frames absent from extraction.
#[derive(Default)]
pub(crate) struct Tracking {
    previous: HashMap<Entity, (usize, u32)>,
    current: HashMap<Entity, (usize, u32)>,
    next: u32,
    lights: Vec<((u32, Entity), Light)>,
}
impl Tracking {
    fn key(&mut self, entity: Entity, source: usize) -> u32 {
        let key = match self.previous.get(&entity) {
            Some(&(old, key)) if old == source => key,
            _ => {
                self.next = self.next.wrapping_add(1).max(1);
                self.next
            }
        };
        self.current.insert(entity, (source, key));
        key
    }
}
type Objects<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static GlobalTransform,
        Option<&'static SceneObject>,
        Option<&'static PointEmitter>,
        Option<&'static MaterialOverride>,
    ),
    Or<(With<SceneObject>, With<PointEmitter>)>,
>;
pub(crate) fn extract(
    objects: Objects,
    parents: Query<(Option<&ChildOf>, Option<&SceneObject>)>,
    cameras: Query<&crate::camera::Orbit>,
    mut output: ResMut<RenderFrame>,
    mut cache: Local<HashMap<Entity, bool>>,
    mut path: Local<Vec<Entity>>,
    mut tracking: Local<Tracking>,
) {
    output.revision = output.revision.wrapping_add(1);
    output.camera = cameras.single().ok().copied();
    output.instances.clear();
    output.lights.clear();
    cache.clear();
    let max_depth = parents.iter().len();
    for (entity, transform, object, emitter, material) in &objects {
        // Resolve parents iteratively. Imported trees may be deep, and a
        // gameplay-only parent need not itself reference geometry.
        let mut cursor = entity;
        let visible = loop {
            if let Some(&v) = cache.get(&cursor) {
                break v;
            }
            let Ok((parent, node)) = parents.get(cursor) else {
                break false;
            };
            path.push(cursor);
            if node.is_some_and(|n| !n.visible) || path.len() > max_depth {
                break false;
            }
            let Some(next) = parent else { break true };
            cursor = next.parent();
        };
        for id in path.drain(..) {
            cache.insert(id, visible);
        }
        let world = transform.to_matrix();
        if let Some(object) = object {
            output.instances.push(Instance {
                motion_key: tracking.key(entity, object.source),
                material: material.map(|m| m.0),
                id: object.id,
                source: object.source,
                visible,
                world,
            });
        }
        if visible
            && let Some(light) = emitter
            && light.enabled
        {
            tracking.lights.push((
                (object.map_or(u32::MAX, |v| v.id), entity),
                Light::Point {
                    position: world.w_axis.truncate(),
                    range: light.range,
                    intensity: Vec3::from(light.color) * light.intensity,
                },
            ));
        }
    }
    let tracking = &mut *tracking;
    tracking.previous.clear();
    std::mem::swap(&mut tracking.previous, &mut tracking.current);
    tracking.lights.sort_unstable_by_key(|(id, _)| *id);
    output
        .lights
        .extend(tracking.lights.drain(..).map(|(_, light)| light));
    // Archetype moves and system parallelism must not change depth ties.
    output
        .instances
        .sort_unstable_by_key(|instance| instance.id);
}
