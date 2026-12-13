//! A scoped native watcher coalesces save/rename bursts and decodes files on
//! a worker. Dropping the subscription disconnects the channel and ends it.
use crate::editor::{Reload, Sources};
use anyhow::{Context, Result};
use notify::{EventKind, RecursiveMode, Watcher};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::mpsc,
    time::Duration,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Library {
    pub assets: Option<PathBuf>,
    pub sources: Sources,
}

pub(crate) fn update_world(w: &mut bevy_ecs::world::World, studio: &crate::studio::Studio) {
    use crate::asset::SharedModel;
    use bevy_asset::Assets;
    let model = w.resource::<bevy_tileink::WindowScene>().model.clone();
    if let Some(mut shared) = w.resource_mut::<Assets<SharedModel>>().get_mut(&model) {
        *shared = studio.model.clone();
    }
    if let Some(map) = studio.environment_map.clone() {
        w.insert_non_send(bevy_tileink::Environment(map));
    }
}

#[cfg(feature = "desktop")]
pub(crate) fn watch_game(app: &mut bevy_app::App, studio: crate::studio::Studio) -> Result<()> {
    use bevy_ecs::prelude::World;
    let library = Library {
        assets: None,
        sources: studio.sources(),
    };
    if library.sources.files().next().is_none() {
        return Ok(());
    }
    let (tx, rx) = mpsc::channel();
    let watch = library.watch(move |event| {
        let _ = tx.send(event);
    })?;
    let rx = std::sync::Mutex::new(rx);
    struct LiveAssets {
        studio: crate::studio::Studio,
        _watch: Watch,
    }
    app.world_mut().insert_non_send(LiveAssets {
        studio,
        _watch: watch,
    });
    app.add_systems(bevy_app::PreUpdate, move |world: &mut World| {
        for change in rx.lock().unwrap().try_iter() {
            match change {
                Change::Assets(data) => {
                    let mut live = world.remove_non_send::<LiveAssets>().unwrap();
                    match live.studio.apply_reload(*data) {
                        Ok(_) => update_world(world, &live.studio),
                        Err(e) => eprintln!("Reload skipped · {e}"),
                    }
                    world.insert_non_send(live);
                }
                Change::Error(e) => eprintln!("Reload failed · {e}"),
                Change::Files(_) => {}
            }
        }
    });
    Ok(())
}
pub enum Change {
    Files(Vec<PathBuf>),
    Assets(Box<Reload>),
    Error(String),
}

pub struct Watch {
    _watch: notify::RecommendedWatcher,
}

pub fn supported(p: &Path) -> bool {
    matches!(
        extension(p).as_str(),
        "gltf" | "glb" | "obj" | "stl" | "hdr" | "exr"
    )
}
fn extension(p: &Path) -> String {
    p.extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase()
}
fn collect(dir: &Path, files: &mut Vec<PathBuf>) -> Result<()> {
    for entry in dir.read_dir()? {
        let item = entry?;
        let kind = item.file_type()?;
        if kind.is_dir() {
            collect(&item.path(), files)?
        } else if kind.is_file() && supported(&item.path()) {
            files.push(item.path());
        }
    }
    Ok(())
}
impl Library {
    pub fn files(&self) -> Result<Vec<PathBuf>> {
        let mut files = Vec::new();
        if let Some(dir) = &self.assets {
            collect(dir, &mut files)?;
        }
        files.sort();
        Ok(files)
    }
    fn affected(&self, paths: &BTreeSet<PathBuf>) -> (bool, bool, bool) {
        let mut list = false;
        let mut models = false;
        let mut sky = false;
        for p in paths {
            list |= self.assets.as_ref().is_some_and(|root| p.starts_with(root));
            sky |= self.sources.panorama.as_ref().is_some_and(|path| path == p);
            let auxiliary = matches!(
                extension(p).as_str(),
                "bin" | "jpeg" | "jpg" | "png" | "mtl" | "webp" | "ktx2"
            );
            models |= self
                .sources
                .base
                .iter()
                .chain(&self.sources.imports)
                .any(|source| {
                    p == source
                        || source.starts_with(p)
                        || (auxiliary
                            && matches!(extension(source).as_str(), "gltf" | "obj" | "glb")
                            && source.parent().is_some_and(|root| p.starts_with(root)))
                });
        }
        (list, models, sky)
    }
    pub fn watch(&self, send: impl Fn(Change) + Send + 'static) -> Result<Watch> {
        let (tx, rx) = mpsc::channel();
        let mut watch =
            notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
                if !matches!(&event,Ok(e) if matches!(e.kind,EventKind::Access(_))) {
                    let _ = tx.send(event);
                }
            })?;
        let mut roots = BTreeSet::new();
        if let Some(root) = &self.assets {
            roots.insert(root.as_path());
        }
        for source in self.sources.files() {
            roots.insert(source.parent().context("asset directory")?);
        }
        let mut active: Vec<&Path> = Vec::new();
        for root in roots {
            if !active.iter().any(|dir| root.starts_with(dir)) {
                watch.watch(root, RecursiveMode::Recursive)?;
                active.push(root);
            }
        }
        let library = self.clone();
        std::thread::Builder::new()
            .name("asset-library".into())
            .spawn(move || {
                let report = |result: Result<Change>| {
                    send(result.unwrap_or_else(|e| Change::Error(format!("{e:#}"))))
                };
                let index = || report(library.files().map(Change::Files));
                if library.assets.is_some() {
                    index();
                }
                while let Ok(first) = rx.recv() {
                    let mut paths = BTreeSet::new();
                    let mut next = Some(first);
                    while let Some(event) = next {
                        match event {
                            Ok(event) => paths.extend(event.paths),
                            Err(e) => send(Change::Error(e.to_string())),
                        }
                        next = rx.recv_timeout(Duration::from_millis(160)).ok();
                    }
                    let (list, models, sky) = library.affected(&paths);
                    if list {
                        index();
                    }
                    if models || sky {
                        report(
                            library
                                .sources
                                .decode(models, sky)
                                .map(|value| Change::Assets(Box::new(value))),
                        );
                    }
                }
            })?;
        Ok(Watch { _watch: watch })
    }
}
