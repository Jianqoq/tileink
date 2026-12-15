//! Only explicitly registered authoring components cross the document boundary.
//! Typed Bevy reflection is shared by the Inspector, undo records and file loading.
use super::{Scene, Studio};
use anyhow::{Context, Result, ensure};
use bevy_ecs::{
    prelude::Component,
    reflect::{AppTypeRegistry, ReflectComponent},
    world::EntityWorldMut,
};
use bevy_reflect::{
    FromReflect, GetTypeRegistration, Reflect, TypeRegistry,
    serde::{TypedReflectDeserializer, TypedReflectSerializer},
};
use serde::de::DeserializeSeed;
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Component, Reflect, Default)]
#[reflect(Component)]
#[type_path = "tileink_viewer::editor::components"]
pub struct Annotation {
    pub label: String,
    pub priority: i32,
    pub reviewed: bool,
}

pub use bevy_tileink::PointEmitter;

pub type Values = BTreeMap<String, Value>;
#[derive(Clone)]
struct Schema {
    access: ReflectComponent,
    initial: Value,
    decode: fn(&Value, &TypeRegistry) -> Result<Box<dyn Reflect>>,
}
#[derive(Clone, Default)]
pub struct Components {
    pub(crate) install: Option<fn(&mut bevy_app::App)>,
    pub(super) types: AppTypeRegistry,
    actions: BTreeMap<&'static str, &'static str>,
    schemas: BTreeMap<&'static str, Schema>,
}
impl Components {
    /// Register user components here or supply a catalog to Loaded::open_with.
    pub fn editor() -> Self {
        let mut c = Self::default();
        c.register::<crate::physics::PhysicsBody>()
            .expect("physics schema");
        c.register::<crate::timeline::ik::TwoBoneIk>()
            .expect("IK schema");
        c.register::<crate::navigation::Walker>()
            .expect("navigation agent");
        c.register::<crate::navigation::Obstacle>()
            .expect("navigation blocker");
        c.register::<crate::navigation::WalkSurface>()
            .expect("navigation surface");
        c.register::<crate::timeline::Animator>()
            .expect("animation schema");
        c.register::<super::partition::WorldCell>()
            .expect("world cell schema");
        c.register::<super::partition::CellLod>()
            .expect("distant cell schema");
        c.register::<Annotation>().expect("annotation schema");
        c.register::<crate::game::Spin>().expect("motion schema");
        c.register::<bevy_tileink::native::Lens>()
            .expect("lens schema");
        c.register::<bevy_tileink::ParticleEmitter>()
            .expect("particle schema");
        c.register::<PointEmitter>().expect("light schema");
        c.register::<bevy_tileink::CurveSegment>()
            .expect("curve schema");
        c.register::<bevy_tileink::ui::UiNode>()
            .expect("game UI schema");
        c
    }
    /// Projects publish stable event keys with editor-facing labels from GameProject::register.
    /// Switching display languages or renaming a menu item leaves saved actions intact.
    pub fn register_ui_action(&mut self, key: &'static str, label: &'static str) -> Result<()> {
        ensure!(
            !key.is_empty() && key.trim() == key && !label.trim().is_empty(),
            "empty UI action name"
        );
        ensure!(
            !key.starts_with("tileink.") && !self.ui_actions().any(|(id, _)| id == key),
            "reserved or duplicate UI action {key}"
        );
        self.actions.insert(key, label);
        Ok(())
    }
    pub fn ui_actions(&self) -> impl Iterator<Item = (&'static str, &'static str)> + '_ {
        [
            ("", "No action"),
            ("activate", "Send click event"),
            (super::ui::HIDE, "Hide this element"),
            (super::ui::TOGGLE, "Toggle children"),
        ]
        .into_iter()
        .chain(self.actions.iter().map(|(&k, &v)| (k, v)))
    }
    pub fn register<
        T: Component + Reflect + bevy_reflect::TypePath + FromReflect + GetTypeRegistration + Default,
    >(
        &mut self,
    ) -> Result<()> {
        use bevy_ecs::prelude::{ChildOf, Children, Name};
        use bevy_transform::components::{GlobalTransform, Transform, TransformTreeChanged};
        use std::any::TypeId;
        let path = T::type_path();
        // These components are maintained by the hierarchy and TransformPlugin.
        // Removing one through a generic inspector invalidates the live scene.
        let reserved = [
            TypeId::of::<Name>(),
            TypeId::of::<super::SceneObject>(),
            TypeId::of::<ChildOf>(),
            TypeId::of::<Children>(),
            TypeId::of::<Transform>(),
            TypeId::of::<GlobalTransform>(),
            TypeId::of::<TransformTreeChanged>(),
        ];
        ensure!(
            !reserved.contains(&TypeId::of::<T>()),
            "{path} is maintained by the scene"
        );
        ensure!(
            !self.schemas.contains_key(path),
            "duplicate component {path}"
        );
        let mut registry = self.types.write();
        registry.register::<T>();
        registry.register_type_data::<T, ReflectComponent>();
        let initial = serde_json::to_value(TypedReflectSerializer::new(&T::default(), &registry))?;
        let schema = Schema {
            access: registry
                .get_type_data::<ReflectComponent>(std::any::TypeId::of::<T>())
                .context("component access")?
                .clone(),
            initial,
            decode: |value, registry| {
                let registration = registry
                    .get(std::any::TypeId::of::<T>())
                    .context("missing type")?;
                let dynamic =
                    TypedReflectDeserializer::new(registration, registry).deserialize(value)?;
                let concrete =
                    T::from_reflect(dynamic.as_ref()).context("incompatible reflected data")?;
                // Non-finite floats cannot round-trip through a JSON document.
                let typed = serde_json::to_value(TypedReflectSerializer::new(&concrete, registry))?;
                TypedReflectDeserializer::new(registration, registry).deserialize(&typed)?;
                if let Some(l) = concrete
                    .as_any()
                    .downcast_ref::<bevy_tileink::native::Lens>()
                {
                    ensure!(
                        (1.0..179.).contains(&l.fov_degrees) && l.near > 0. && l.far > l.near,
                        "invalid camera lens"
                    );
                }
                if let Some(lod) = concrete
                    .as_any()
                    .downcast_ref::<super::partition::CellLod>()
                {
                    ensure!(lod.valid(), "invalid distant cell range or texture limit");
                }
                if let Some(cell) = concrete
                    .as_any()
                    .downcast_ref::<super::partition::WorldCell>()
                {
                    ensure!(cell.valid(), "invalid world partition bounds or distances");
                }
                if let Some(body) = concrete
                    .as_any()
                    .downcast_ref::<crate::physics::PhysicsBody>()
                {
                    ensure!(
                        body.valid(),
                        "invalid collider dimensions, surface or movement settings"
                    );
                }
                if let Some(w) = concrete
                    .as_any()
                    .downcast_ref::<crate::navigation::Walker>()
                {
                    ensure!(
                        (0. ..=1e4).contains(&w.speed)
                            && w.offset.is_finite()
                            && w.target.iter().all(|x| x.is_finite()),
                        "invalid destination or speed"
                    );
                }
                if let Some(o) = concrete
                    .as_any()
                    .downcast_ref::<crate::navigation::Obstacle>()
                {
                    ensure!((0. ..=1e4).contains(&o.radius), "invalid obstacle radius");
                }
                if let Some(w) = concrete
                    .as_any()
                    .downcast_ref::<crate::navigation::WalkSurface>()
                {
                    ensure!(
                        (0. ..=89.).contains(&w.slope) && (0. ..=2048.).contains(&w.clearance),
                        "invalid navigation slope or clearance"
                    );
                }
                if let Some(p) = concrete
                    .as_any()
                    .downcast_ref::<bevy_tileink::ParticleEmitter>()
                {
                    ensure!(
                        p.extract(glam::Mat4::IDENTITY).valid(),
                        "invalid particle settings or curves"
                    );
                }
                if let Some(ik) = concrete
                    .as_any()
                    .downcast_ref::<crate::timeline::ik::TwoBoneIk>()
                {
                    ensure!(ik.valid(), "invalid two-bone target, pole or weight");
                }
                if let Some(graph) = concrete
                    .as_any()
                    .downcast_ref::<crate::timeline::Animator>()
                {
                    graph.validate()?;
                }
                if let Some(node) = concrete.as_any().downcast_ref::<bevy_tileink::ui::UiNode>() {
                    ensure!(node.valid(), "invalid UI layout, size or style");
                }
                if let Some(curve) = concrete
                    .as_any()
                    .downcast_ref::<bevy_tileink::CurveSegment>()
                {
                    ensure!(
                        curve.extract(glam::Mat4::IDENTITY).valid(),
                        "invalid curve dimensions or color"
                    );
                }
                if let Some(light) = concrete.as_any().downcast_ref::<PointEmitter>() {
                    ensure!(
                        light.range > 0.
                            && light.intensity >= 0.
                            && light
                                .color
                                .iter()
                                .all(|c| (0.0..=1.).contains(c) && c * light.intensity <= 65504.),
                        "invalid light range, color or intensity"
                    );
                }
                Ok(Box::new(concrete))
            },
        };
        (schema.decode)(&schema.initial, &registry)?;
        self.schemas.insert(path, schema);
        Ok(())
    }
    pub fn type_info(&self, path: &str) -> Option<&'static bevy_reflect::TypeInfo> {
        self.types
            .read()
            .get_with_type_path(path)
            .map(|r| r.type_info())
    }
    pub fn paths(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.schemas.keys().copied()
    }
    pub(super) fn initial(&self, path: &str) -> Result<Value> {
        Ok(self.schema(path)?.initial.clone())
    }
    fn schema(&self, path: &str) -> Result<&Schema> {
        self.schemas
            .get(path)
            .with_context(|| format!("unregistered component {path}"))
    }
    pub(super) fn validate(&self, values: &Values) -> Result<()> {
        let types = self.types.read();
        for (path, value) in values {
            (self.schema(path)?.decode)(value, &types)
                .with_context(|| format!("invalid component {path}"))?;
        }
        Ok(())
    }
    pub(super) fn restore(&self, entity: &mut EntityWorldMut, values: &Values) {
        let types = self.types.read();
        for (&path, schema) in &self.schemas {
            if let Some(value) = values.get(path) {
                let decoded = (schema.decode)(value, &types).expect("validated component snapshot");
                schema.access.insert(entity, decoded.as_ref(), &types);
            } else if schema.access.contains(entity.as_readonly()) {
                schema.access.remove(entity);
            }
        }
    }
}
impl Scene {
    pub fn components(&self, index: usize) -> Values {
        let entity = self.world().entity(self.entity(index));
        let types = self.catalog.types.read();
        self.catalog
            .schemas
            .iter()
            .filter_map(|(&path, schema)| {
                let value = schema.access.reflect(entity)?;
                let json = serde_json::to_value(TypedReflectSerializer::new(value, &types))
                    .expect("validated component");
                Some((path.to_owned(), json))
            })
            .collect()
    }
    pub fn catalog(&self) -> &Components {
        &self.catalog
    }
}
impl Studio {
    pub fn add_component(&mut self, path: &str) -> Result<()> {
        let schema = self.scene.catalog.schema(path)?;
        ensure!(
            !schema
                .access
                .contains(self.scene.world().entity(self.scene.entity(self.selected))),
            "already attached"
        );
        self.write_component(path, Some(schema.initial.clone()))
    }
    /// Validate the entire replacement before touching the ECS or the undo stack.
    pub fn write_component(&mut self, path: &str, value: Option<Value>) -> Result<()> {
        let schema = self.scene.catalog.schema(path)?.clone();
        let entity = self.scene.entity(self.selected);
        let types = self.scene.catalog.types.clone();
        let decoded = value
            .map(|v| (schema.decode)(&v, &types.read()))
            .transpose()?;
        if decoded.is_none() {
            ensure!(
                schema.access.contains(self.scene.world().entity(entity)),
                "missing component"
            );
        }
        self.edit(None, |s| {
            s.scene.extraction_dirty = true;
            let mut e = s.scene.app.world_mut().entity_mut(entity);
            if let Some(component) = decoded {
                schema
                    .access
                    .insert(&mut e, component.as_ref(), &types.read());
            } else {
                schema.access.remove(&mut e);
            }
        });
        self.reset_history();
        Ok(())
    }
}
