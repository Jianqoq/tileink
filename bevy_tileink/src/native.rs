//! Bevy's CPU asset and scene types are sufficient for extraction. No Bevy
//! render device or render sub-app is installed, including for materials.
mod deform;
mod mesh;
use crate::{
    Instance, RenderFrame, SceneObject, WindowScene,
    asset::{Material, Model, Node, SharedModel},
};
use bevy_asset::{AssetId, Assets};
use bevy_camera::{Camera, Camera3d, Projection, visibility::Visibility};
use bevy_ecs::{prelude::*, system::SystemParam};
use bevy_image::Image;
use bevy_light::{DirectionalLight, PointLight, SpotLight};
use bevy_mesh::{Mesh, Mesh3d};
pub use mesh::primitive;
/// Material fields use the same linear values, texture slots and UV transforms
/// as imported models. Maps index the asset's own image table.
#[derive(bevy_asset::Asset, bevy_reflect::TypePath, Clone, Default)]
pub struct SurfaceMaterial {
    pub surface: Material,
    pub images: Vec<crate::asset::MaterialImage>,
}
#[derive(Component, Clone)]
pub struct Surface3d(pub bevy_asset::Handle<SurfaceMaterial>);
use bevy_transform::components::GlobalTransform;
use glam::{Mat4, Vec3};
use std::collections::{BTreeSet, HashMap};
use tileink::scene3d::{View, pbr::Light};

/// Small reflected camera component for portable scenes. A native Camera3d
/// supplied by the game takes priority over this authoring lens.
#[derive(Component, bevy_reflect::Reflect)]
#[reflect(Component)]
pub struct Lens {
    pub enabled: bool,
    pub fov_degrees: f32,
    pub near: f32,
    pub far: f32,
    pub priority: i32,
}
impl Default for Lens {
    fn default() -> Self {
        Self {
            enabled: true,
            fov_degrees: 55.,
            near: 0.05,
            far: 1000.,
            priority: 0,
        }
    }
}
pub(crate) fn init(app: &mut bevy_app::App) {
    app.init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<Image>>();
    app.init_resource::<Assets<SurfaceMaterial>>()
        .init_resource::<Assets<bevy_mesh::skinning::SkinnedMeshInverseBindposes>>();
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct Key {
    mesh: AssetId<Mesh>,
    mat: Option<AssetId<SurfaceMaterial>>,
}
#[derive(Default)]
pub(crate) struct Cache {
    base: Option<SharedModel>,
    keys: BTreeSet<Key>,
    sources: HashMap<Key, usize>,
    motion: HashMap<Entity, (Key, u32)>,
    next: u32,
}

#[derive(SystemParam)]
pub(crate) struct Scene<'w, 's> {
    rigs: deform::Rigs<'w, 's>,
    config: Res<'w, WindowScene>,
    base: Res<'w, Assets<SharedModel>>,
    meshes: Res<'w, Assets<Mesh>>,
    authored: Query<'w, 's, (Entity, &'static SceneObject)>,
    objects: Query<'w, 's, (Entity, &'static Mesh3d, &'static GlobalTransform)>,
    bindings: Query<'w, 's, &'static Surface3d>,
    materials: Res<'w, Assets<SurfaceMaterial>>,
    parents: Query<
        'w,
        's,
        (
            Option<&'static ChildOf>,
            Option<&'static Visibility>,
            Option<&'static SceneObject>,
        ),
    >,
    lenses: Query<
        'w,
        's,
        (
            Entity,
            &'static Lens,
            &'static GlobalTransform,
            Option<&'static SceneObject>,
        ),
    >,
    cameras: Query<
        'w,
        's,
        (
            Entity,
            &'static Camera,
            &'static Projection,
            &'static GlobalTransform,
        ),
        With<Camera3d>,
    >,
    points: Query<'w, 's, (Entity, &'static PointLight, &'static GlobalTransform)>,
    spots: Query<'w, 's, (Entity, &'static SpotLight, &'static GlobalTransform)>,
    suns: Query<'w, 's, (Entity, &'static DirectionalLight, &'static GlobalTransform)>,
}
impl Scene<'_, '_> {
    fn visible(&self, mut e: Entity) -> bool {
        for _ in 0..=self.parents.iter().len() {
            let Ok((parent, v, node)) = self.parents.get(e) else {
                return false;
            };
            if node.is_some_and(|n| !n.visible) || v == Some(&Visibility::Hidden) {
                return false;
            }
            if v == Some(&Visibility::Visible) {
                return true;
            }
            let Some(p) = parent else { return true };
            e = p.parent()
        }
        false
    }
    fn key(&self, entity: Entity, mesh: &Mesh3d) -> Key {
        Key {
            mesh: mesh.0.id(),
            mat: self.bindings.get(entity).ok().map(|m| m.0.id()),
        }
    }
    fn dirty(&self) -> bool {
        if self.materials.is_changed() {
            return true;
        }
        self.meshes.is_changed()
    }
    fn camera(&self) -> Option<View> {
        self.cameras
            .iter()
            .filter_map(|(entity, c, p, t)| {
                let Projection::Perspective(p) = p else {
                    return None;
                };
                if !c.is_active
                    || !self.visible(entity)
                    || !(p.fov > 0.
                        && p.fov < std::f32::consts::PI
                        && p.near > 0.
                        && p.far > p.near
                        && p.far.is_finite())
                {
                    return None;
                }
                let (_, rotation, pos) = t.to_scale_rotation_translation();
                let camera = Mat4::from_rotation_translation(rotation, pos).inverse();
                camera.is_finite().then_some((
                    (c.order, entity),
                    View {
                        camera,
                        vertical_fov: p.fov,
                        near: p.near,
                        far: p.far,
                        ..Default::default()
                    },
                ))
            })
            .max_by_key(|v| v.0)
            .map(|v| v.1)
            .or_else(|| {
                self.lenses
                    .iter()
                    .filter(|(e, l, _, _)| l.enabled && self.visible(*e))
                    .max_by_key(|(_, l, _, o)| (l.priority, o.map(|n| n.id)))
                    .map(|(_, l, t, _)| {
                        let (_, r, p) = t.to_scale_rotation_translation();
                        View {
                            camera: Mat4::from_rotation_translation(r, p).inverse(),
                            vertical_fov: l.fov_degrees.to_radians(),
                            near: l.near,
                            far: l.far,
                            ..Default::default()
                        }
                    })
            })
    }
    fn lights(&self, out: &mut Vec<Light>) {
        let mut lights = vec![];
        for (id, l, t) in &self.points {
            if self.visible(id) && l.range > 0. && l.intensity >= 0. {
                let c = l.color.to_linear();
                lights.push((
                    id,
                    Light::Point {
                        position: t.translation(),
                        range: l.range,
                        intensity: Vec3::new(c.red, c.green, c.blue)
                            * (l.intensity / (4. * std::f32::consts::PI)),
                    },
                ));
            }
        }
        for (id, l, t) in &self.spots {
            if self.visible(id)
                && l.range > 0.
                && l.intensity >= 0.
                && l.inner_angle >= 0.
                && l.outer_angle > l.inner_angle
                && l.outer_angle < std::f32::consts::FRAC_PI_2
            {
                let c = l.color.to_linear();
                lights.push((
                    id,
                    Light::Spot {
                        position: t.translation(),
                        axis: *t.forward(),
                        inner: l.inner_angle,
                        outer: l.outer_angle,
                        range: l.range,
                        intensity: Vec3::new(c.red, c.green, c.blue)
                            * (l.intensity / (4. * std::f32::consts::PI)),
                    },
                ));
            }
        }
        for (id, l, t) in &self.suns {
            if self.visible(id) && l.illuminance >= 0. {
                let c = l.color.to_linear();
                lights.push((
                    id,
                    Light::Directional {
                        toward: -*t.forward(),
                        irradiance: Vec3::new(c.red, c.green, c.blue) * l.illuminance,
                    },
                ));
            }
        }
        lights.sort_by_key(|l| l.0);
        out.extend(lights.into_iter().map(|l| l.1));
    }
    fn compile(&self, cache: &mut Cache) -> SharedModel {
        let mut model = cache.base.as_deref().cloned().unwrap_or_default();
        cache.sources.clear();
        let mut materials = HashMap::new();
        for &key in &cache.keys {
            let Some(mesh) = self.meshes.get(key.mesh) else {
                continue;
            };
            let result = (|| -> anyhow::Result<_> {
                let mut prim = primitive(mesh, model.materials.len())?;
                if let Some(mat) = key.mat {
                    let m = self
                        .materials
                        .get(mat)
                        .ok_or_else(|| anyhow::anyhow!("awaiting SurfaceMaterial"))?;
                    if let Some(i) = materials.get(&mat) {
                        prim.material = *i;
                        return Ok((prim, None));
                    }
                    let mut surface = m.surface.clone();
                    surface.validate().map_err(|e| anyhow::anyhow!("{e}"))?;
                    for map in surface.maps.iter_mut().flatten() {
                        anyhow::ensure!(map.image < m.images.len(), "invalid material image");
                        map.image += model.images.len();
                    }
                    materials.insert(mat, prim.material);
                    model.images.extend_from_slice(&m.images);
                    return Ok((prim, Some(surface)));
                }
                Ok((
                    prim,
                    Some(Material {
                        metallic: 0.,
                        ..Default::default()
                    }),
                ))
            })();
            let (prim, mat) = match result {
                Ok(v) => v,
                Err(e) => {
                    model.warnings.push(e.to_string());
                    continue;
                }
            };
            cache.sources.insert(key, model.nodes.len());
            let i = model.primitives.len();
            model.nodes.push(Node {
                name: "Mesh3d".into(),
                parent: None,
                local: Mat4::IDENTITY,
                primitives: i..i + 1,
            });
            model.primitives.push(prim);
            if let Some(mat) = mat {
                model.materials.push(mat);
                model.material_names.push("Mesh material".into());
            }
        }
        model.into()
    }
}
pub(crate) fn extract(s: Scene, mut frame: ResMut<RenderFrame>, mut cache: Local<Cache>) {
    frame.native_camera = s.camera();
    s.lights(&mut frame.lights);
    let base = s.base.get(&s.config.model);
    let keys: BTreeSet<_> = s.objects.iter().map(|(id, m, _)| s.key(id, m)).collect();
    frame.poses.clear();
    for (id, o) in &s.authored {
        if s.rigs.active(id)
            && let Some(pose) = s.rigs.pose(id)
            && let Ok(idx) = frame.instances.binary_search_by_key(&o.id, |o| o.id)
        {
            let motion_key = frame.instances[idx].motion_key;
            frame.poses.insert(motion_key, pose);
        }
    }
    if keys.is_empty() {
        // Removing the last native object must clear the last presented frame.
        frame.native_model = if base.is_some() {
            None
        } else {
            frame
                .native_model
                .take()
                .filter(|m| m.nodes.is_empty())
                .or_else(|| Some(Model::default().into()))
        };
        if !cache.keys.is_empty() {
            *cache = Cache::default()
        }
        return;
    }
    if s.dirty()
        || keys != cache.keys
        || cache.base.as_deref().map(std::ptr::from_ref) != base.map(|m| std::ptr::from_ref(&**m))
    {
        cache.base = base.cloned();
        cache.keys = keys;
        frame.native_model = Some(s.compile(&mut cache));
    }
    let mut old = std::mem::take(&mut cache.motion);
    let mut next_id = u32::MAX;
    let n = frame.instances.len();
    for (id, m, t) in &s.objects {
        let key = s.key(id, m);
        let Some(&source) = cache.sources.get(&key) else {
            continue;
        };
        while frame.instances[..n]
            .binary_search_by_key(&next_id, |o| o.id)
            .is_ok()
        {
            next_id -= 1
        }
        let motion_key = match old.remove(&id) {
            Some((k, v)) if k == key => v,
            _ => {
                cache.next = cache.next.wrapping_add(1).max(1);
                u32::MAX - cache.next
            }
        };
        if s.rigs.active(id)
            && let Some(pose) = s.rigs.pose(id)
        {
            frame.poses.insert(motion_key, pose);
        }
        cache.motion.insert(id, (key, motion_key));
        frame.instances.push(Instance {
            segment: None,
            id: next_id,
            material: None,
            motion_key,
            source,
            world: t.to_matrix(),
            visible: s.visible(id),
        });
        next_id -= 1;
    }
    frame.instances[n..].reverse();
    // Hand-authored documents may already use the top of the u32 range.
    if n > 0 && n < frame.instances.len() && frame.instances[n - 1].id > frame.instances[n].id {
        frame.instances.sort_unstable_by_key(|o| o.id);
    }
}
