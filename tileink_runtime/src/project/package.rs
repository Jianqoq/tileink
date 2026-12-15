//! Build a relocatable directory beside the chosen output. A failed copy or
//! validation never replaces an existing release and never edits the project.
use super::{FILE, Project};
use anyhow::{Context, Result, ensure};
use std::{
    fs,
    path::{Path, PathBuf},
};
impl Project {
    /// Standalone games prefer a co-located manifest. During cargo run use the
    /// source project, never the caller's current working directory.
    pub fn runtime(development: &Path) -> Result<Self> {
        let exe = std::env::current_exe()?;
        let dir = exe.parent().context("game directory")?;
        Self::open(if dir.join(FILE).try_exists()? {
            dir
        } else {
            development
        })
    }
    /// Only the asset tree, launch document and executable belong to a release.
    /// The staging directory must be outside the asset tree to avoid recursion.
    pub fn package(&self, game: &Path, destination: &Path) -> Result<PathBuf> {
        let dest = std::path::absolute(destination)?;
        let parent = dest
            .parent()
            .context("choose a new release directory")?
            .canonicalize()?;
        ensure!(!dest.try_exists()?, "release destination already exists");
        ensure!(
            self.assets != self.root && !parent.starts_with(&self.assets),
            "release output overlaps assets"
        );
        let stage = tempfile::Builder::new()
            .prefix(".tileink-release-")
            .tempdir_in(parent)?;
        let out = stage.path();
        let assets = out.join(self.assets.strip_prefix(&self.root)?);
        copy_tree(&self.assets, &assets)?;
        let scene = out.join(self.scene.strip_prefix(&self.root)?);
        if !scene.exists() {
            fs::create_dir_all(scene.parent().unwrap())?;
            fs::copy(&self.scene, &scene)?;
        }
        fs::copy(self.root.join(FILE), out.join(FILE))?;
        let name = format!("game{}", std::env::consts::EXE_SUFFIX);
        let binary = out.join(&name);
        ensure!(!binary.exists(), "game name conflicts with asset path");
        fs::copy(game, &binary)?;
        let packaged = Self::open(out)?;
        validate_scene(&packaged)?;
        ensure!(
            !dest.try_exists()?,
            "release destination appeared during build"
        );
        fs::rename(stage.path(), &dest)?;
        Ok(dest.join(name))
    }
}
fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to)?;
    for item in fs::read_dir(from)? {
        let entry = item?;
        let t = entry.file_type()?;
        let input = entry.path();
        let output = to.join(entry.file_name());
        ensure!(
            !t.is_symlink() && input.canonicalize()? == input,
            "linked assets are not portable"
        );
        if t.is_dir() {
            copy_tree(&input, &output)?
        } else {
            ensure!(t.is_file(), "unsupported asset");
            fs::copy(&input, &output)?;
        }
    }
    Ok(())
}
fn validate_scene(p: &Project) -> Result<()> {
    check_document(p, &p.scene, true, &mut std::collections::HashSet::new())
}

// Check references in the staging tree, including embedded source recipes
// and every reachable leaf cell. The launching project may still exist on
// this machine, so merely opening a model is insufficient for relocatability.
fn check_document(
    p: &Project,
    file: &Path,
    root: bool,
    seen: &mut std::collections::HashSet<PathBuf>,
) -> Result<()> {
    use bevy_reflect::TypePath;
    let document = fs::File::open(file)?;
    ensure!(document.metadata()?.len() <= 64 << 20, "scene too large");
    let data: serde_json::Value = serde_json::from_reader(std::io::BufReader::new(document))?;
    let scene_dir = file.parent().context("missing scene folder")?;
    let check = |path: &Path| -> Result<PathBuf> {
        let resolved = scene_dir.join(path).canonicalize().ok();
        resolved
            .filter(|s| path.is_relative() && s.starts_with(&p.assets) && s.is_file())
            .with_context(|| {
                format!(
                    "move referenced file {} into project assets and save the scene",
                    path.display()
                )
            })
    };
    for path in [&data["model"], &data["scene"]["panorama"]]
        .into_iter()
        .filter_map(|v| v.as_str())
    {
        check(Path::new(path))?;
    }
    for v in data["imports"].as_array().into_iter().flatten() {
        let source: crate::editor::Source = serde_json::from_value(v.clone())?;
        let mut files = Vec::new();
        source.file_paths(&mut files);
        for path in files {
            check(path)?;
        }
    }
    for v in data["scene"]["prefabs"].as_array().into_iter().flatten() {
        check(Path::new(
            v["file"].as_str().context("invalid prefab file")?,
        ))?;
    }
    for n in data["scene"]["nodes"]
        .as_array()
        .context("missing scene nodes")?
    {
        for key in [
            crate::editor::partition::WorldCell::type_path(),
            crate::editor::partition::CellLod::type_path(),
        ] {
            if let Some(cell) = n["components"].get(key) {
                ensure!(root, "streaming cells must be leaf scenes");
                let path = cell["scene"].as_str().context("invalid cell")?;
                if !path.is_empty() {
                    let next = check(Path::new(path))?;
                    ensure!(
                        next.extension()
                            .is_some_and(|s| s.eq_ignore_ascii_case("tkscene")),
                        "expected a scene cell"
                    );
                    if seen.insert(next.clone()) {
                        check_document(p, &next, false, seen)?;
                    }
                }
            }
        }
    }
    Ok(())
}

#[test]
fn relocation_copies_assets_and_refuses_overwrite_or_escape() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let p = Project::create(dir.path().join("Project"))?;
    let exe = dir.path().join("binary");
    fs::write(&exe, [1, 2, 3])?;
    fs::write(p.assets.join("test.asset"), [4, 5, 6])?;
    let dest = dir.path().join("Build");
    assert!(p.package(&exe, &p.assets.join("recursive")).is_err());
    let game = p.package(&exe, &dest)?;
    assert_eq!(fs::read(&game)?, [1, 2, 3]);
    assert!(!dest.join("src").exists() && !dest.join("Cargo.toml").exists());
    assert!(p.package(&exe, &dest).is_err());
    let relocated = Project::open(&dest)?;
    assert_eq!(fs::read(relocated.assets.join("test.asset"))?, [4, 5, 6]);
    crate::editor::Loaded::open(&relocated.scene)?;
    let mut json: serde_json::Value = serde_json::from_reader(fs::File::open(&p.scene)?)?;
    json["model"] = serde_json::Value::String(exe.display().to_string());
    fs::write(&p.scene, serde_json::to_vec(&json)?)?;
    let rejected = dir.path().join("Bad");
    assert!(p.package(&exe, &rejected).is_err() && !rejected.exists());
    Ok(())
}

#[test]
fn relocation_validates_cells_and_embedded_scene_sources() -> Result<()> {
    use crate::editor::{Components, partition::WorldCell};
    use bevy_reflect::TypePath;
    let dir = tempfile::tempdir()?;
    let project = Project::create(dir.path().join("project"))?;
    let exe = dir.path().join("binary");
    fs::write(&exe, [1])?;
    let mut layer = crate::studio::Studio::blank(Components::editor());
    let cell = project.assets.join("cell.tkscene");
    layer.save_scene(&cell)?;
    let mut world = crate::studio::Studio::blank(Components::editor());
    let key = WorldCell::type_path();
    world.add_component(key)?;
    world.write_component(
        key,
        Some(serde_json::json!({"scene":cell,"half_size":[4.,5.,6.],"preload":3.,"margin":2.})),
    )?;
    world.save_scene(&project.scene)?;
    project.package(&exe, &dir.path().join("Good"))?;
    let mut json: serde_json::Value = serde_json::from_slice(&fs::read(&cell)?)?;
    json["imports"] =
        serde_json::json!([{"layer":1,"name":"bay","blank":true,"base":null,"parts":[exe]}]);
    fs::write(&cell, serde_json::to_vec(&json)?)?;
    assert!(project.package(&exe, &dir.path().join("Escape")).is_err());
    fs::remove_file(&cell)?;
    assert!(project.package(&exe, &dir.path().join("Missing")).is_err());
    Ok(())
}
