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
    let data: serde_json::Value = serde_json::from_reader(fs::File::open(&p.scene)?)?;
    let scene_dir = p.scene.parent().unwrap();
    let check = |v: &serde_json::Value| -> Result<()> {
        if let Some(path) = v.as_str() {
            let path = Path::new(path);
            ensure!(
                path.is_relative()
                    && scene_dir
                        .join(path)
                        .canonicalize()
                        .is_ok_and(|s| s.starts_with(&p.assets) && s.is_file()),
                "move referenced file {} into project assets and save the scene",
                path.display()
            );
        }
        Ok(())
    };
    check(&data["model"])?;
    check(&data["scene"]["panorama"])?;
    for v in data["imports"].as_array().into_iter().flatten() {
        check(v)?
    }
    for v in data["scene"]["prefabs"].as_array().into_iter().flatten() {
        check(&v["file"])?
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
