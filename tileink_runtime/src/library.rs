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

struct SourceAsset {
    handle: bevy_asset::Handle<crate::asset::SharedModel>,
    baseline: crate::asset::SharedModel,
    environment: Option<std::rc::Rc<tileink::scene3d::pbr::EnvironmentMap>>,
}
pub(crate) fn track(
    w: &mut bevy_ecs::world::World,
    s: &crate::studio::Studio,
    handle: bevy_asset::Handle<crate::asset::SharedModel>,
) {
    w.insert_non_send(SourceAsset {
        handle,
        baseline: s.model.clone(),
        environment: s.environment_map.clone(),
    });
}
pub(crate) fn update_world(w: &mut bevy_ecs::world::World, studio: &crate::studio::Studio) {
    use crate::asset::SharedModel;
    use bevy_asset::Assets;
    let Some(mut source) = w.remove_non_send::<SourceAsset>() else {
        return;
    };
    // An HDR-only reload must not overwrite the game's copy-on-write model,
    // and a game is free to select a different handle after Startup.
    if !std::ptr::eq(&*studio.model, &*source.baseline) {
        if let Some(mut shared) = w
            .resource_mut::<Assets<SharedModel>>()
            .get_mut(&source.handle)
        {
            *shared = studio.model.clone();
        }
        crate::animation::refresh(w, &source.baseline, &studio.model);
        source.baseline = studio.model.clone();
    }
    if let Some(map) = &studio.environment_map
        && source
            .environment
            .as_ref()
            .is_none_or(|old| !std::rc::Rc::ptr_eq(old, map))
    {
        source.environment = Some(map.clone());
        w.insert_non_send(bevy_tileink::Environment(map.clone()));
    }
    w.insert_non_send(source);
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
                Change::Files(_) | Change::Prefab(_) => {}
            }
        }
    });
    Ok(())
}
pub enum Change {
    Files(Vec<PathBuf>),
    Prefab(Box<crate::editor::PreparedPrefab>),
    Assets(Box<Reload>),
    Error(String),
}

#[test]
fn compressed_image_edits_refresh_only_related_source_trees() {
    let library = Library {
        assets: None,
        sources: Sources {
            base: Some("room/scene.glb".into()),
            imports: vec![],
            blank: false,
            dependencies: ["room/image.KTX2", "room/map.Basis", "room/sub/normal.basis"]
                .map(PathBuf::from)
                .into(),
            prefabs: vec![],
            panorama: None,
        },
    };
    for name in ["room/image.KTX2", "room/map.Basis", "room/sub/normal.basis"] {
        assert_eq!(
            library.affected(&BTreeSet::from([name.into()])),
            (false, true, false)
        );
    }
    assert_eq!(
        library.affected(&BTreeSet::from([
            "garden/sky.basis".into(),
            "room/unrelated.basis".into()
        ])),
        (false, false, false)
    );
}

pub struct Watch {
    _watch: notify::RecommendedWatcher,
}

pub fn supported(p: &Path) -> bool {
    matches!(
        extension(p).as_str(),
        "gltf" | "glb" | "obj" | "stl" | "hdr" | "exr" | "tkprefab"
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
            models |= self
                .sources
                .base
                .iter()
                .chain(
                    self.sources
                        .imports
                        .iter()
                        .filter_map(crate::editor::Source::file),
                )
                .chain(&self.sources.dependencies)
                .any(|source| source.starts_with(p));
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
        let mut library = self.clone();
        std::thread::Builder::new()
            .name("asset-library".into())
            .spawn(move || {
                let report = |result: Result<Change>| {
                    send(result.unwrap_or_else(|e| Change::Error(format!("{e:#}"))))
                };
                let watch_files = std::sync::Arc::new(std::sync::Mutex::new(
                    library.sources.dependencies.clone(),
                ));
                let index = |library: &Library| report(library.files().map(Change::Files));
                if library.assets.is_some() {
                    index(&library);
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
                    library
                        .sources
                        .dependencies
                        .clone_from(&watch_files.lock().unwrap());
                    let (list, models, sky) = library.affected(&paths);
                    for p in &paths {
                        if library.sources.prefabs.contains(p) {
                            report(
                                crate::editor::PreparedPrefab::read(p)
                                    .map(|prepared| Change::Prefab(Box::new(prepared))),
                            );
                        }
                    }
                    if list {
                        index(&library);
                    }
                    if models || sky {
                        report(library.sources.decode(models, sky).map(|mut value| {
                            value.watch = Some(watch_files.clone());
                            Change::Assets(Box::new(value))
                        }));
                    }
                }
            })?;
        Ok(Watch { _watch: watch })
    }
}
