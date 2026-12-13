//! A prefab is a portable subtree. Each link keeps the last synchronized
//! values in scene coordinates, so a three-way merge can preserve local edits.
use super::{Node, Origin, Source, assets::MountModel, scene};
use crate::studio::Studio;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};
#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub(crate) struct Link {
    pub(super) file: PathBuf,
    base: Vec<Node>,
    keys: Vec<u32>,
}
#[derive(Serialize, Deserialize)]
struct Template {
    version: u32,
    nodes: Vec<Node>,
    sources: Vec<Source>,
}
pub(super) fn validate_links(links: &[Link], nodes: &[Node]) -> Result<()> {
    let ids: HashSet<_> = nodes.iter().map(|n| n.id).collect();
    let mut linked = HashSet::new();
    for l in links {
        ensure!(
            !l.base.is_empty()
                && l.base.len() == l.keys.len()
                && l.keys.iter().collect::<HashSet<_>>().len() == l.keys.len()
                && l.base
                    .iter()
                    .all(|n| ids.contains(&n.id) && linked.insert(n.id)),
            "invalid prefab instance"
        );
    }
    Ok(())
}
impl Template {
    fn read(path: &Path) -> Result<Self> {
        let f = std::fs::File::open(path)?;
        ensure!(f.metadata()?.len() <= 16 << 20, "prefab exceeds 16 MiB");
        let data: Self = serde_json::from_reader(f)?;
        ensure!(
            data.version == 1
                && !data.nodes.is_empty()
                && data.nodes.len() <= 100_000
                && data.nodes.len() == data.sources.len(),
            "invalid prefab"
        );
        let mut ids = HashSet::new();
        for n in &data.nodes {
            ensure!(
                n.id != 0
                    && n.parent.map_or(ids.is_empty(), |p| ids.contains(&p))
                    && ids.insert(n.id),
                "invalid prefab hierarchy"
            );
        }
        Ok(data)
    }
    fn write(&self, path: &Path, replace: bool) -> Result<()> {
        ensure!(
            path.extension().is_some_and(|s| s == "tkprefab"),
            "choose a .tkprefab file"
        );
        let mut f = tempfile::NamedTempFile::new_in(path.parent().context("prefab directory")?)?;
        serde_json::to_writer_pretty(&mut f, self)?;
        ensure!(
            f.as_file().metadata()?.len() <= 16 << 20,
            "prefab exceeds 16 MiB"
        );
        f.as_file().sync_all()?;
        if replace {
            f.persist(path)?;
        } else {
            f.persist_noclobber(path)?;
        }
        Ok(())
    }
}
fn merge(before: &Value, local: &Value, updated: &mut Value) {
    if before == local {
        return;
    }
    match (before, local, updated) {
        (Value::Object(b), Value::Object(l), Value::Object(u)) => {
            for k in b.keys() {
                if !l.contains_key(k) {
                    u.remove(k);
                }
            }
            for (k, v) in l {
                match (b.get(k), u.get_mut(k)) {
                    (Some(old), Some(new)) => merge(old, v, new),
                    (Some(old), None) if old == v => {}
                    _ => {
                        u.insert(k.clone(), v.clone());
                    }
                }
            }
        }
        (Value::Array(b), Value::Array(l), Value::Array(u))
            if b.len() == l.len() && u.len() == l.len() =>
        {
            for ((old, val), new) in b.iter().zip(l).zip(u) {
                merge(old, val, new)
            }
        }
        (_, value, new) => *new = value.clone(),
    }
}
impl Studio {
    pub(super) fn unlink_missing(&mut self) {
        let ids: HashSet<_> = (0..self.scene.len())
            .map(|i| self.scene.object(i).id)
            .collect();
        self.prefabs
            .retain(|l| l.base.iter().all(|n| ids.contains(&n.id)));
    }
    pub fn prefab_path(&self) -> Option<&Path> {
        let id = self.scene.object(self.selected).id;
        self.prefabs
            .iter()
            .find(|l| l.base.iter().any(|n| n.id == id))
            .map(|l| l.file.as_path())
    }
    fn recipe(&self, node: &mut Node, dir: &Path) -> Result<Source> {
        let mount = self.imports.partition_point(|m| m.nodes <= node.source);
        let src = if mount > 0 {
            let m = &self.imports[mount - 1];
            node.source -= m.nodes;
            m.path.clone()
        } else {
            match &self.source {
                Origin::Builtin => {
                    node.source += 1;
                    Source::Sample { sample: () }
                }
                Origin::Blank => Source::Builtin {
                    primitive: super::Kind::Empty,
                },
                Origin::File(p) => {
                    node.source += 1;
                    Source::File(p.clone())
                }
                Origin::Runtime => anyhow::bail!("save from a disk-backed model"),
            }
        };
        src.map_path(|p| Ok(pathdiff::diff_paths(p, dir).unwrap_or_else(|| p.clone())))
    }
    pub fn create_prefab(&mut self, path: &Path) -> Result<()> {
        let path = std::path::absolute(path)?;
        let dir = path.parent().context("missing directory")?.canonicalize()?;
        let mut base = self.scene.snapshot();
        let mut ids = HashSet::from([base[self.selected].id]);
        base.retain(|n| {
            ids.contains(&n.id)
                || n.parent
                    .is_some_and(|p| ids.contains(&p) && ids.insert(n.id))
        });
        ensure!(
            !self
                .prefabs
                .iter()
                .flat_map(|l| &l.base)
                .any(|n| ids.contains(&n.id)),
            "subtree already linked"
        );
        let mut nodes = base.clone();
        nodes[0].parent = None;
        let sources = nodes
            .iter_mut()
            .map(|n| self.recipe(n, &dir))
            .collect::<Result<_>>()?;
        let keys = nodes.iter().map(|n| n.id).collect();
        Template {
            version: 1,
            nodes,
            sources,
        }
        .write(&path, false)?;
        let file = path.canonicalize()?;
        self.edit(None, |s| s.prefabs.push(Link { file, keys, base }));
        Ok(())
    }
    fn resolve_slot(&mut self, src: Source, index: usize) -> Result<usize> {
        let primary = matches!(
            (&self.source, &src),
            (Origin::Builtin, Source::Sample { .. })
        ) || matches!((&self.source,&src),(Origin::File(a),Source::File(b)) if a==b);
        if primary && index > 0 && self.asset_nodes(0).contains(&(index - 1)) {
            return Ok(index - 1);
        }
        let slot = match self.imports.iter().position(|m| m.path == src) {
            Some(i) => i + 1,
            None => {
                let m = self.model.mount(src.read()?)?;
                self.defaults.extend(
                    self.model.materials[m.materials..]
                        .iter()
                        .map(super::Factors::from),
                );
                self.imports.push(m);
                self.gpu = None;
                self.preview = None;
                self.imports.len()
            }
        };
        let range = self.asset_nodes(slot);
        ensure!(index < range.len(), "prefab asset changed");
        Ok(range.start + index)
    }
    pub fn instantiate_prefab(&mut self, path: &Path) -> Result<()> {
        self.apply_template(path, true)
    }
    pub fn sync_prefab(&mut self, path: &Path) -> Result<()> {
        self.apply_template(path, false)
    }
    fn apply_template(&mut self, path: &Path, insert: bool) -> Result<()> {
        let file = path.canonicalize()?;
        let mut template = Template::read(&file)?;
        let old = self.entry();
        let result = (|| -> Result<_> {
            for (n, s) in template.nodes.iter_mut().zip(template.sources) {
                let source =
                    s.map_path(|p| Ok(file.parent().unwrap().join(p).canonicalize()?))?;
                n.source = self.resolve_slot(source, n.source)?;
                self.scene.catalog().validate(&n.components)?;
            }
            let mut nodes = self.scene.snapshot();
            let mut links = self.prefabs.clone();
            let mut selected = self.selected;
            let keys: Vec<_> = template.nodes.iter().map(|n| n.id).collect();
            if insert {
                let start = self.next_ids(keys.len())?;
                let map: HashMap<_, _> = keys
                    .iter()
                    .enumerate()
                    .map(|(i, &key)| (key, start + i as u32))
                    .collect();
                let mut base = template.nodes;
                let mut groups = HashMap::new();
                for n in &mut base {
                    n.id = map[&n.id];
                    n.placement = *groups.entry(n.placement).or_insert(n.id);
                    n.parent = n.parent.map(|p| map[&p]);
                }
                selected = nodes.len();
                nodes.extend_from_slice(&base);
                links.push(Link { file, keys, base });
            } else {
                let indices: HashMap<_, _> =
                    nodes.iter().enumerate().map(|(i, n)| (n.id, i)).collect();
                for link in links.iter_mut().filter(|l| l.file == file) {
                    ensure!(
                        link.keys == keys,
                        "prefab hierarchy changed, instantiate the new revision"
                    );
                    let ids: HashMap<_, _> = keys
                        .iter()
                        .copied()
                        .zip(link.base.iter().map(|n| n.id))
                        .collect();
                    for (prior, n) in link.base.iter_mut().zip(&template.nodes) {
                        let local = &mut nodes[indices[&prior.id]];
                        let mut new = n.clone();
                        new.id = prior.id;
                        new.placement = prior.placement;
                        new.parent = n.parent.map_or(prior.parent, |p| Some(ids[&p]));
                        let mut updated = serde_json::to_value(&new)?;
                        merge(
                            &serde_json::to_value(&*prior)?,
                            &serde_json::to_value(&*local)?,
                            &mut updated,
                        );
                        // Unit quaternions cannot be merged axis by axis.
                        if local.rotation != prior.rotation {
                            updated["rotation"] = serde_json::to_value(local.rotation)?;
                        }
                        *local = serde_json::from_value(updated)?;
                        self.scene.catalog().validate(&local.components)?;
                        *prior = new;
                    }
                }
            }
            scene::validate(&nodes, &self.model)?;
            validate_links(&links, &nodes)?;
            Ok((nodes, links, selected))
        })();
        let (nodes, links, selected) = match result {
            Ok(v) => v,
            Err(e) => {
                while self.imports.len() > old.mounts {
                    self.detach_last();
                }
                return Err(e);
            }
        };
        if links != self.prefabs {
            self.prefabs = links;
            self.scene.restore(&nodes);
            self.selected = selected;
            self.record_structure(old);
        }
        Ok(())
    }
    /// Publish edited values using template-local IDs and source slots.
    pub fn publish_prefab(&mut self) -> Result<()> {
        let file = self.prefab_path().context("select a prefab")?.to_owned();
        let id = self.scene.object(self.selected).id;
        let link = self
            .prefabs
            .iter()
            .find(|l| l.base.iter().any(|n| n.id == id))
            .unwrap();
        let mut template = Template::read(&file)?;
        ensure!(
            template
                .nodes
                .iter()
                .map(|n| n.id)
                .eq(link.keys.iter().copied()),
            "prefab changed"
        );
        let nodes: HashMap<_, _> = self
            .scene
            .snapshot()
            .into_iter()
            .map(|n| (n.id, n))
            .collect();
        for (n, old) in template.nodes.iter_mut().zip(&link.base) {
            *n = Node {
                id: n.id,
                placement: n.placement,
                parent: n.parent,
                source: n.source,
                ..nodes[&old.id].clone()
            };
        }
        template.write(&file, true)?;
        self.sync_prefab(&file)
    }
}
