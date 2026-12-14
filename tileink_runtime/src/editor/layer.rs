//! Additive scenes are materialized at import time. The parent document owns
//! a copy of editable data plus portable source recipes, not a live child
//! document dependency. Keep all decoding off the ECS and GPU owner thread.
use super::{
    Components, Factors, Import, Loaded, Node, Source, Studio, assets::MountModel, prefab, scene,
};
use crate::asset::{Model, SharedModel};
use anyhow::{Context, Result, ensure};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

pub struct PreparedLayer {
    pub(super) loaded: Loaded,
    name: String,
}
impl PreparedLayer {
    pub fn start(
        path: PathBuf,
        catalog: Components,
    ) -> std::io::Result<std::thread::JoinHandle<Result<Self>>> {
        std::thread::Builder::new()
            .name("scene-layer".into())
            .spawn(move || Self::read(path, catalog))
    }
    pub fn read(path: impl AsRef<Path>, catalog: Components) -> Result<Self> {
        let path = path.as_ref();
        ensure!(
            path.extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("tkscene")),
            "expected a .tkscene layer"
        );
        let name = path
            .file_stem()
            .context("missing scene name")?
            .to_string_lossy()
            .into_owned();
        let loaded = Loaded::open_with(path, catalog)?;
        Ok(Self { loaded, name })
    }
}
pub(super) fn decode(
    name: &str,
    base: Option<&Path>,
    blank: bool,
    imports: &[Source],
) -> Result<Model> {
    ensure!(!blank || base.is_none(), "invalid layer root");
    let mut model = match base {
        Some(p) => SharedModel::load(p)?.into_owned(),
        None if blank => super::creation::blank_model(),
        None => bevy_tileink::sample(),
    };
    model.name = name.into();
    for part in imports {
        model.mount(part.read()?)?;
    }
    Ok(model)
}

impl Studio {
    pub fn add_layer(&mut self, prepared: PreparedLayer) -> Result<()> {
        let PreparedLayer { loaded, name } = prepared;
        let mut snap = loaded.snapshot.context("expected a scene")?;
        let root = self.next_ids(snap.nodes.len() + 1)?;
        let start = self.scene.len();
        let mut model = loaded.model.into_owned();
        model.name.clone_from(&name);
        let mut instance = root;
        // A removed layer may still have live assets and undo records.
        while self
            .imports
            .iter()
            .any(|m| matches!(m.path,Source::Layer{layer,..} if layer==instance))
        {
            instance = instance.checked_add(1).context("layer IDs exhausted")?;
        }
        let path = Source::Layer {
            layer: instance,
            name: name.clone(),
            base: loaded.source,
            blank: loaded.blank,
            parts: loaded.imports.into_iter().map(|m| m.path).collect(),
        };
        let old = self.entry();
        let mut nodes = self.scene.snapshot();
        let mut links = self.prefabs.clone();
        let mount = self.model.mount(Import { path, model })?;
        let result = (|| -> Result<()> {
            nodes.push(Node {
                id: root,
                placement: root,
                source: mount.nodes,
                name,
                parent: None,
                visible: true,
                material: None,
                translation: [0.; 3],
                rotation: [0., 0., 0., 1.],
                scale: [1.; 3],
                components: Default::default(),
            });
            let ids: HashMap<_, _> = snap
                .nodes
                .iter()
                .enumerate()
                .map(|(i, n)| (n.id, root + 1 + i as u32))
                .collect();
            let mut groups = HashMap::new();
            for n in &snap.nodes {
                groups.entry(n.placement).or_insert(ids[&n.id]);
            }
            let rebase = |node: &mut Node| -> Result<()> {
                node.id = *ids.get(&node.id).context("unknown layer entity")?;
                node.placement = *groups
                    .get(&node.placement)
                    .context("unknown layer placement")?;
                node.parent = Some(match node.parent {
                    Some(id) => *ids.get(&id).context("missing parent")?,
                    None => root,
                });
                node.source = node
                    .source
                    .checked_add(mount.nodes + 1)
                    .context("layer mesh overflow")?;
                if let Some(index) = &mut node.material {
                    *index = index
                        .checked_add(mount.materials)
                        .context("layer material overflow")?;
                }
                self.scene.catalog().validate(&node.components)?;
                Ok(())
            };
            for n in &mut snap.nodes {
                rebase(n)?;
            }
            for link in &mut snap.prefabs {
                for n in &mut link.base {
                    rebase(n)?;
                }
            }
            nodes.append(&mut snap.nodes);
            links.append(&mut snap.prefabs);
            scene::validate(&nodes, &self.model)?;
            prefab::validate_links(&links, &nodes)
        })();
        if let Err(error) = result {
            self.model.detach(mount);
            return Err(error);
        }
        restore_materials(
            &mut self.model.materials[mount.materials..],
            snap.materials,
            &snap.defaults,
            |base| self.defaults.push(base),
        );
        self.imports.push(mount);
        self.gpu = None;
        self.preview = None;
        self.prefabs = links;
        self.scene.restore(&nodes);
        self.selected = start;
        self.record_structure(old);
        self.focus(false);
        Ok(())
    }
}

pub(super) fn restore_materials(
    materials: &mut [tileink::scene3d::pbr::Material],
    factors: Vec<Factors>,
    prior: &[Factors],
    mut record: impl FnMut(Factors),
) {
    for (i, (mat, mut f)) in materials.iter_mut().zip(factors).enumerate() {
        let mut base = Factors::from(&*mat);
        if let Some(previous) = prior.get(i) {
            f.rebase(previous, &mut base);
        }
        record(base);
        f.apply(mat);
    }
}
