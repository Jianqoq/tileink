//! Bevy scene editing for the native Tileink host. ECS data stays on the UI
//! thread. File decoding is independent of both the Bevy App and GPU device.
mod batch;
pub use batch::Batch;
mod creation;
pub mod partition;
mod prefab;
pub use creation::{Kind, Source};
pub(crate) use prefab::Link;
pub use prefab::PreparedPrefab;
mod assets;
mod reload;
pub use reload::{Reload, Sources};
pub mod gizmo;
pub mod ui;
pub use assets::Import;
pub(crate) use assets::Mount;
mod components;
pub use components::{Annotation, Components, PointEmitter};
pub mod bake;
mod layer;
mod project;
pub use layer::PreparedLayer;
mod scene;
mod shader_serde;
mod spatial;
mod terrain;
use crate::studio::{Settings, Studio};
pub use project::Loaded;
use scene::Node;
pub use scene::{Scene, SceneObject};
use serde::{Deserialize, Serialize};
use std::{
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};
use tileink::scene3d::pbr::{EnvironmentMap, Material};

#[derive(Serialize, Deserialize, Clone)]
pub(crate) struct Factors {
    #[serde(default)]
    overrides: u8,
    color: [f32; 4],
    metallic: f32,
    roughness: f32,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "shader_serde"
    )]
    shader: Option<std::sync::Arc<tileink::scene3d::pbr::graph::Graph>>,
}
impl Factors {
    fn apply(self, m: &mut Material) {
        m.color = self.color;
        m.roughness = self.roughness;
        m.metallic = self.metallic;
        m.shader = self.shader;
    }
}
impl From<&Material> for Factors {
    fn from(m: &Material) -> Self {
        Self {
            overrides: 0,
            color: m.color,
            metallic: m.metallic,
            roughness: m.roughness,
            shader: m.shader.clone(),
        }
    }
}

/// Snapshots contain editable values and references only. Mesh, texture and
/// pipeline data stays shared through undo/redo and continuous slider edits.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Snapshot {
    nodes: Vec<Node>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    prefabs: Vec<Link>,
    materials: Vec<Factors>,
    #[serde(default)]
    defaults: Vec<Factors>,
    selected: usize,
    settings: Settings,
    #[serde(default)]
    game_view: Option<crate::views::GameView>,
    variant: Option<usize>,
    color_set: usize,
    panorama: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    baked: Option<std::sync::Arc<bevy_tileink::settings::Baked>>,
}
pub(crate) enum Origin {
    Builtin,
    Blank,
    File(PathBuf),
    Runtime,
}
struct Entry {
    terrains: terrain::Terrains,
    mounts: usize,
    detached: Vec<assets::Detached>,
    revision: u64,
    state: Snapshot,
    environment: Option<Rc<EnvironmentMap>>,
}
#[derive(Default)]
pub(crate) struct History {
    undo: std::collections::VecDeque<Entry>,
    redo: Vec<Entry>,
    last: Option<(&'static str, usize, Instant)>,
    next: u64,
    revision: u64,
    saved: u64,
}
impl Studio {
    fn snapshot(&self) -> Snapshot {
        Snapshot {
            nodes: self.scene.snapshot(),
            prefabs: self.prefabs.clone(),
            selected: self.selected,
            materials: self.model.materials.iter().map(Factors::from).collect(),
            defaults: self.defaults.clone(),
            settings: self.settings,
            game_view: Some(self.game_view),
            variant: self.variant,
            color_set: self.color_set,
            panorama: self.panorama.clone(),
            baked: self.baked().cloned(),
        }
    }
    fn restore(&mut self, state: Snapshot) {
        self.scene.restore(&state.nodes);
        self.prefabs = state.prefabs;
        for (i, (m, mut f)) in self
            .model
            .materials
            .iter_mut()
            .zip(state.materials)
            .enumerate()
        {
            if let Some(previous) = state.defaults.get(i) {
                f.rebase(previous, &mut self.defaults[i]);
            }
            f.apply(m);
        }
        self.selected = state.selected;
        self.settings = state.settings;
        self.game_view = state.game_view.unwrap_or(crate::views::GameView {
            scale: self.settings.scale,
            filter: self.settings.filter,
            sampling: self.settings.sampling,
            effects: self.settings.effects,
            camera: None,
        });
        self.variant = state.variant;
        self.color_set = state.color_set;
        self.panorama = state.panorama;
        self.scene
            .app
            .world_mut()
            .resource_mut::<bevy_tileink::RenderFrame>()
            .baked = state.baked;
        self.bounds_world.clear();
        self.reset_history();
    }
    fn entry(&self) -> Entry {
        Entry {
            terrains: self.terrain_history(),
            mounts: self.imports.len(),
            detached: vec![],
            revision: self.history.revision,
            state: self.snapshot(),
            environment: self.environment_map.clone(),
        }
    }
    pub fn dirty(&self) -> bool {
        self.history.revision != self.history.saved
    }
    pub fn edit(&mut self, field: Option<&'static str>, apply: impl FnOnce(&mut Self)) {
        let merge = field.is_some_and(|key| {
            self.history.last.is_some_and(|(prev, i, t)| {
                prev == key && i == self.selected && t.elapsed() < Duration::from_millis(500)
            })
        });
        let old = (!merge).then(|| self.entry());
        self.record(old, field);
        apply(self);
        // Discrete commands and undo/redo must start on the same sample,
        // including headless edits. A continuous field drag can reproject
        // earlier samples unless it replaces a fragment program.
        if field.is_none()
            || self.history.undo.back().is_some_and(|entry| {
                entry
                    .state
                    .materials
                    .iter()
                    .zip(&self.model.materials)
                    .any(|(old, new)| !match (&old.shader, &new.shader) {
                        (Some(a), Some(b)) => std::sync::Arc::ptr_eq(a, b),
                        (None, None) => true,
                        _ => false,
                    })
            })
        {
            self.reset_history();
        }
    }
    fn record(&mut self, old: Option<Entry>, field: Option<&'static str>) {
        if let Some(entry) = old {
            let limit = (250_000 / (entry.state.nodes.len() + entry.state.materials.len()).max(1))
                .clamp(1, 100);
            while self.history.undo.len() >= limit {
                self.history.undo.pop_front();
            }
            self.history.undo.push_back(entry);
        }
        self.history.redo.clear();
        self.history.next += 1;
        self.history.revision = self.history.next;
        self.history.last = field.map(|key| (key, self.selected, Instant::now()));
    }
    fn recover(&mut self, entry: Entry) {
        for (i, t) in entry.terrains {
            self.restore_terrain(i, t);
        }
        self.restore(entry.state);
        self.environment_map = entry.environment;
        self.history.revision = entry.revision;
        self.history.last = None;
    }
    pub fn undo(&mut self) -> bool {
        let Some(previous) = self.history.undo.pop_back() else {
            return false;
        };
        let mut current = self.entry();
        let imported = previous.mounts < self.imports.len();
        while previous.mounts < self.imports.len() {
            current.detached.push(self.detach_last());
        }
        self.history.redo.push(current);
        self.recover(previous);
        if imported {
            self.focus(false);
        }
        true
    }
    pub fn redo(&mut self) -> bool {
        let Some(mut next) = self.history.redo.pop() else {
            return false;
        };
        self.history.undo.push_back(self.entry());
        let imported = !next.detached.is_empty();
        while let Some(part) = next.detached.pop() {
            self.reattach(part);
        }
        self.recover(next);
        if imported {
            self.focus(false);
        }
        true
    }
    pub fn set_environment(&mut self, panorama: Option<(PathBuf, EnvironmentMap)>) {
        self.panorama = panorama.as_ref().map(|(path, _)| path.clone());
        self.environment_map = panorama.map(|(_, map)| Rc::new(map));
        self.reset_history();
    }
    pub fn duplicate(&mut self) -> anyhow::Result<()> {
        self.batch(&[self.selected], Batch::Duplicate).map(|_| ())
    }
    pub fn delete_selected(&mut self) -> anyhow::Result<()> {
        self.batch(&[self.selected], Batch::Delete).map(|_| ())
    }
    fn record_structure(&mut self, old: Entry) {
        self.record(Some(old), None);
        self.bounds_world.clear();
        self.reset_history();
    }
}
