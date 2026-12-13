//! A project names a start scene and an asset root. Opening it is data-only.
//! Trusted Rust code is linked into two ordinary Cargo binaries, never loaded
//! into an already running Bevy World across an unstable Rust ABI.
mod package;
mod template;
use crate::editor::{Components, Loaded};
use anyhow::{Context, Result, ensure};
use bevy_app::{App, Plugin};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    version: u32,
    name: String,
    assets: PathBuf,
    scene: PathBuf,
}
#[derive(Clone, Debug)]
pub struct Project {
    pub root: PathBuf,
    pub name: String,
    pub assets: PathBuf,
    pub scene: PathBuf,
}
pub const FILE: &str = "game.tkproject";

/// Explicitly allow-list types for authoring. Game systems run only in Play
/// and the standalone app, never in the authoring world.
pub trait GameProject: Plugin + Default {
    fn register(catalog: &mut Components) -> Result<()>;
}

impl Project {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let path = if path.is_dir() {
            path.join(FILE)
        } else {
            path.to_owned()
        }
        .canonicalize()?;
        let root = path.parent().context("missing project root")?.to_owned();
        ensure!(path.file_name() == Some(FILE.as_ref()), "choose {FILE}");
        let file = fs::File::open(path)?;
        ensure!(
            file.metadata()?.len() <= 65536,
            "project manifest too large"
        );
        let manifest: Manifest = serde_json::from_reader(file)?;
        ensure!(
            manifest.version == 1 && !manifest.name.trim().is_empty(),
            "invalid project name or version"
        );
        let resolve = |path: &Path| -> Result<PathBuf> {
            ensure!(path.is_relative(), "expected a project-relative path");
            let item = root.join(path).canonicalize()?;
            ensure!(item.starts_with(&root), "path outside project");
            Ok(item)
        };
        let assets = resolve(&manifest.assets)?;
        let scene = resolve(&manifest.scene)?;
        ensure!(
            assets.is_dir()
                && scene.is_file()
                && scene
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("tkscene")),
            "invalid asset directory or startup scene"
        );
        Ok(Self {
            root,
            name: manifest.name,
            assets,
            scene,
        })
    }

    /// Publish the manifest last. Never write into an existing directory.
    pub fn create(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .context("choose a project directory name")?;
        ensure!(!name.trim().is_empty(), "empty project name");
        fs::create_dir(path).context("choose a new project directory")?;
        let assets = PathBuf::from("assets");
        let scene = PathBuf::from("scenes/main.tkscene");
        fs::create_dir(path.join(&assets))?;
        fs::create_dir(path.join("scenes"))?;
        crate::studio::Studio::default().save_scene(path.join(&scene))?;
        template::write(path)?;
        let doc = Manifest {
            version: 1,
            name: name.into(),
            assets,
            scene,
        };
        fs::write(path.join(FILE), serde_json::to_vec_pretty(&doc)?)?;
        Self::open(path)
    }

    pub fn catalog<G: GameProject>() -> Result<Components> {
        let mut catalog = Components::editor();
        G::register(&mut catalog)?;
        catalog.install = Some(|app: &mut App| {
            app.add_plugins(G::default());
        });
        Ok(catalog)
    }
    pub fn load<G: GameProject>(&self) -> Result<Loaded> {
        Loaded::open_with(&self.scene, Self::catalog::<G>()?)
    }

    #[cfg(feature = "desktop")]
    pub fn run<G: GameProject>(self) -> Result<bevy_app::AppExit> {
        let studio = self.load::<G>()?.activate();
        crate::game::run(
            studio,
            self.name,
            std::env::args_os().any(|v| v == "--smoke"),
        )
    }
}
