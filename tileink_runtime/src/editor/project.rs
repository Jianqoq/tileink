//! Versioned authoring data. Asset references are relative to the project so
//! it travels with its source files. Native resources and Entity IDs are local.
use super::{Origin, Snapshot, assets::MountModel, scene};
use crate::{
    asset::{self, Model, SharedModel},
    studio::Studio,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    io::Write,
    path::{Path, PathBuf},
    rc::Rc,
};
use tileink::scene3d::pbr::EnvironmentMap;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Project {
    version: u32,
    #[serde(default)]
    imports: Vec<super::Source>,
    #[serde(default)]
    blank: bool,
    model: Option<PathBuf>,
    source_nodes: Vec<(String, Option<usize>)>,
    material_names: Vec<String>,
    scene: Snapshot,
}
pub struct Loaded {
    started: std::time::Instant,
    pub(super) catalog: super::Components,
    pub(super) imports: Vec<super::Mount>,
    pub(super) model: SharedModel,
    path: Option<PathBuf>,
    pub(super) source: Option<PathBuf>,
    pub(super) blank: bool,
    pub(super) snapshot: Option<Snapshot>,
    environment: Option<EnvironmentMap>,
}
fn is_project(path: &Path) -> bool {
    path.extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("tkscene"))
}
impl Snapshot {
    // A cell is lazy and may be offline when saving. Rebase paths without
    // requiring the file to exist, including pristine prefab override bases.
    fn map_cells(&mut self, map: impl Fn(&Path) -> PathBuf) -> Result<()> {
        map_cells(
            self.nodes
                .iter_mut()
                .chain(self.prefabs.iter_mut().flat_map(|l| &mut l.base)),
            map,
        )
    }
}
fn map_cells<'a>(
    nodes: impl Iterator<Item = &'a mut super::Node>,
    map: impl Fn(&Path) -> PathBuf,
) -> Result<()> {
    use bevy_reflect::TypePath;
    for n in nodes {
        for key in [
            super::partition::WorldCell::type_path(),
            super::partition::CellLod::type_path(),
        ] {
            if let Some(path) = n.components.get_mut(key).and_then(|v| v.get_mut("scene"))
                && let Some(s) = path.as_str().filter(|s| !s.is_empty())
            {
                *path = serde_json::to_value(map(Path::new(s)))?;
            }
        }
    }
    Ok(())
}
impl Snapshot {
    fn validate(&self, model: &Model, catalog: &super::Components) -> Result<()> {
        scene::validate(&self.nodes, model)?;
        super::prefab::validate_links(&self.prefabs, &self.nodes)?;
        for n in &self.nodes {
            catalog.validate(&n.components)?;
        }
        ensure!(
            self.selected < self.nodes.len() && self.materials.len() == model.materials.len(),
            "invalid selection or material table"
        );
        ensure!(
            self.variant.is_none_or(|v| v < model.variants.len())
                && self.color_set
                    <= model
                        .primitives
                        .iter()
                        .map(|p| p.colors.len())
                        .max()
                        .unwrap_or(0),
            "invalid material choice"
        );
        for m in &self.materials {
            ensure!(
                m.color
                    .iter()
                    .copied()
                    .chain([m.metallic, m.roughness])
                    .all(|f| (0.0..=1.).contains(&f)),
                "invalid material factors"
            );
        }
        if let Some(view) = self.game_view {
            view.validate()?;
        }
        let s = self.settings;
        ensure!(
            (0. ..=1.).contains(&s.baked_diffuse)
                && (0. ..=1.).contains(&s.probe_reflections)
                && self
                    .baked
                    .as_ref()
                    .is_none_or(|b| b.view(s).valid()
                        && model.materials.len() <= b.view(s).material_capacity()),
            "invalid baked lighting"
        );
        ensure!(
            (0.5..=1.5).contains(&s.scale)
                && (0.01..=3.).contains(&s.exposure)
                && (0.0..=3.).contains(&s.environment)
                && (0.0..=8.).contains(&s.fill)
                && (0.0..=12.).contains(&s.intensity)
                && s.direction.is_finite()
                && s.elevation.is_finite()
                && s.elevation.abs() <= std::f32::consts::FRAC_PI_2
                && s.shadow_quality.valid()
                && s.atmosphere.valid()
                && s.ocean.valid()
                && s.sampling.valid()
                && (0.0..=0.25).contains(&s.contact)
                && (0.0..=20.).contains(&s.lod)
                && s.effects.valid(),
            "invalid render settings"
        );
        Ok(())
    }
}
impl Loaded {
    /// Parse the entire document before replacing the live scene. This can run
    /// on a background worker because it never constructs ECS or GPU objects.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        Self::open_with(path, super::Components::editor())
    }
    pub fn open_with(path: impl AsRef<Path>, catalog: super::Components) -> Result<Self> {
        let started = std::time::Instant::now();
        let path = path.as_ref().canonicalize()?;
        if !is_project(&path) {
            return Ok(Self {
                started,
                catalog,
                imports: Vec::new(),
                model: SharedModel::load(&path)?,
                source: Some(path),
                blank: false,
                path: None,
                snapshot: None,
                environment: None,
            });
        }
        let root = path.parent().context("missing project directory")?;
        let file = std::fs::File::open(&path)?;
        ensure!(
            file.metadata()?.len() <= 64 << 20,
            "scene file exceeds 64 MiB"
        );
        let mut project: Project = serde_json::from_reader(std::io::BufReader::new(file))?;
        ensure!(
            project.version == 2 || (project.version == 1 && project.imports.is_empty()),
            "unsupported scene version"
        );
        let source = project
            .model
            .map(|file| root.join(file).canonicalize())
            .transpose()?;
        ensure!(
            !project.blank || source.is_none(),
            "conflicting scene roots"
        );
        let mut model = match source.as_ref() {
            None if project.blank => super::creation::blank_model().into(),
            Some(file) => SharedModel::load(file)?,
            None => bevy_tileink::sample().into(),
        };
        let mut imports = Vec::new();
        let mut seen = std::collections::HashSet::new();
        if let Some(path) = &source {
            seen.insert(super::Source::File(path.clone()));
        }
        for file in project.imports {
            let path = file.map_path(|p| Ok(root.join(p).canonicalize()?))?;
            ensure!(seen.insert(path.clone()), "duplicate source in project");
            imports.push(model.mount(path.read()?)?);
        }
        ensure!(
            model.material_names == project.material_names
                && model
                    .nodes
                    .iter()
                    .map(|n| (&n.name, n.parent))
                    .eq(project.source_nodes.iter().map(|(n, p)| (n, *p))),
            "source hierarchy or material list changed, reopen the model to reimport"
        );
        // Older documents allocated a contiguous ID range per placement.
        // Never pair a missing joint with a different placement's next node.
        for n in &mut project.scene.nodes {
            if n.placement == 0 {
                n.placement = model
                    .rigs
                    .iter()
                    .find_map(|rig| {
                        let i = n.source.checked_sub(rig.offset)?;
                        (i < rig.data.nodes).then(|| n.id.saturating_sub(i as u32).max(1))
                    })
                    .unwrap_or(n.id);
            }
        }
        for link in &mut project.scene.prefabs {
            link.file = root.join(&link.file).canonicalize()?;
        }
        project.scene.map_cells(|p| root.join(p))?;
        project.scene.validate(&model, &catalog)?;
        let environment = if let Some(file) = &mut project.scene.panorama {
            *file = root.join(&*file);
            Some(asset::environment(file)?)
        } else {
            None
        };
        Ok(Self {
            started,
            catalog,
            imports,
            model,
            path: Some(path),
            source,
            blank: project.blank,
            snapshot: Some(project.scene),
            environment,
        })
    }
    pub fn activate(self) -> Studio {
        let mut studio = Studio::with_catalog(self.model, self.catalog);
        studio.document_at = self.started;
        studio.path = self.path;
        studio.imports = self.imports;
        studio.source = self.source.map_or(
            if self.blank {
                Origin::Blank
            } else {
                Origin::Builtin
            },
            Origin::File,
        );
        if let Some(snapshot) = self.snapshot {
            studio.restore(snapshot);
            studio.environment_map = self.environment.map(Rc::new);
            studio.focus(false);
        }
        studio
    }
}
impl Studio {
    /// Save an editor document without modifying its referenced model or HDRI.
    pub fn save_scene(&mut self, path: impl AsRef<Path>) -> Result<()> {
        let path = self.write_scene(path.as_ref())?;
        // Relative anchors in a fresh document acquire a home on first
        // save. Keep that home in the live ECS and both undo directions.
        let dest = path.parent().context("missing document directory")?;
        let prior = self.path.as_deref().and_then(Path::parent);
        if prior != Some(dest) {
            let home = prior.unwrap_or(dest);
            let world = self.scene.app.world_mut();
            for mut cell in world
                .query::<&mut super::partition::WorldCell>()
                .iter_mut(world)
            {
                if !cell.scene.is_empty() && Path::new(&cell.scene).is_relative() {
                    cell.scene = home.join(&cell.scene).to_string_lossy().into_owned();
                }
            }
            for mut cell in world
                .query::<&mut super::partition::CellLod>()
                .iter_mut(world)
            {
                if !cell.scene.is_empty() && Path::new(&cell.scene).is_relative() {
                    cell.scene = home.join(&cell.scene).to_string_lossy().into_owned();
                }
            }
            for entry in self.history.undo.iter_mut().chain(&mut self.history.redo) {
                entry.state.map_cells(|p| home.join(p))?;
            }
            map_cells(self.prefabs.iter_mut().flat_map(|l| &mut l.base), |p| {
                home.join(p)
            })?;
        }
        self.document_at = std::time::Instant::now();
        self.path = Some(path);
        self.history.saved = self.history.revision;
        self.history.last = None;
        Ok(())
    }
    fn write_scene(&self, path: &Path) -> Result<PathBuf> {
        ensure!(is_project(path), "choose a .tkscene file");
        let root = std::path::absolute(path)?
            .parent()
            .context("missing project directory")?
            .canonicalize()?;
        let path = root.join(path.file_name().context("missing scene filename")?);
        // Scene paths travel with the project. Windows separators would be
        // literal filename characters on Unix. Keep cross-drive absolute
        // paths and non-Unicode paths intact for the normal serialization checks.
        let portable = |path: PathBuf| {
            let relative = pathdiff::diff_paths(&path, &root).unwrap_or(path);
            if cfg!(windows)
                && relative.is_relative()
                && let Some(text) = relative.to_str()
            {
                return PathBuf::from(text.replace(std::path::MAIN_SEPARATOR, "/"));
            }
            relative
        };
        // File dialogs on Windows can return a drive path while the project
        // directory has a verbatim prefix. Compare like forms before diffing.
        let relative = |p: &PathBuf| -> Result<PathBuf> {
            let path = p
                .canonicalize()
                .with_context(|| format!("missing asset {}", p.display()))?;
            if path.components().next() != root.components().next() {
                return Ok(path);
            }
            Ok(portable(path))
        };
        let model = match &self.source {
            Origin::Builtin | Origin::Blank => None,
            Origin::File(file) => Some(relative(file)?),
            Origin::Runtime => {
                anyhow::bail!("open the source model from disk before saving a scene")
            }
        };
        let mut scene = self.snapshot();
        scene.validate(&self.model, self.scene.catalog())?;
        let prior = self.path.as_deref().and_then(Path::parent).unwrap_or(&root);
        scene.map_cells(|p| {
            // Windows drive paths and verbatim paths compare as different
            // roots. Resolve existing layers like model assets, while still
            // permitting a link to a layer the author has not created yet.
            let absolute = prior.join(p);
            let resolved = absolute.canonicalize().unwrap_or(absolute);
            portable(resolved)
        })?;
        for link in &mut scene.prefabs {
            link.file = relative(&link.file)?;
        }
        scene.panorama = scene.panorama.as_ref().map(relative).transpose()?;
        let document = Project {
            version: 2,
            blank: matches!(self.source, Origin::Blank),
            imports: self
                .imports
                .iter()
                .map(|i| i.path.map_path(relative))
                .collect::<Result<_>>()?,
            model,
            scene,
            material_names: self.model.material_names.clone(),
            source_nodes: self
                .model
                .nodes
                .iter()
                .map(|n| (n.name.clone(), n.parent))
                .collect(),
        };
        let mut temp = tempfile::NamedTempFile::new_in(&root)?;
        serde_json::to_writer_pretty(&mut temp, &document)?;
        temp.write_all(b"\n")?;
        ensure!(
            temp.as_file().metadata()?.len() <= 64 << 20,
            "scene file exceeds 64 MiB"
        );
        temp.as_file().sync_all()?;
        temp.persist(&path)?;
        Ok(path.canonicalize().unwrap_or(path))
    }

    /// Capture a restart without turning unsaved edits into a user save.
    pub fn checkpoint(&self, dir: &Path) -> Result<()> {
        self.write_scene(&dir.join("resume.tkscene"))?;
        let session = Session {
            path: self.path.clone(),
            dirty: self.dirty(),
            camera: self.camera,
            size: self.size,
        };
        std::fs::write(dir.join("session.json"), serde_json::to_vec(&session)?)?;
        Ok(())
    }
    pub fn resume(dir: &Path, catalog: super::Components) -> Result<Self> {
        let session: Session =
            serde_json::from_reader(std::fs::File::open(dir.join("session.json"))?)?;
        let mut s = Loaded::open_with(dir.join("resume.tkscene"), catalog)?.activate();
        s.path = session.path;
        s.camera = session.camera;
        s.size = session.size;
        if session.dirty {
            s.history.revision = 1;
            s.history.next = 1
        }
        Ok(s)
    }
    pub fn revision(&self) -> u64 {
        self.history.revision
    }
}
#[derive(Serialize, Deserialize)]
struct Session {
    path: Option<PathBuf>,
    dirty: bool,
    camera: crate::camera::Orbit,
    size: [u32; 2],
}
