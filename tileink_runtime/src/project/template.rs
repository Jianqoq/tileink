use anyhow::{Context, Result};
use std::{fs, path::Path};

pub(super) fn write(path: &Path) -> Result<()> {
    let sdk = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .context("missing SDK")?;
    let relative =
        pathdiff::diff_paths(sdk.canonicalize()?, path.canonicalize()?).unwrap_or(sdk.into());
    // Cargo reads these as URLs. Windows canonicalize() returns verbatim
    // paths across volumes, which Cargo cannot parse as file URLs.
    let relative = if relative.is_absolute() {
        sdk
    } else {
        &relative
    };
    let sdk = relative
        .to_str()
        .context("non-UTF8 SDK directory")?
        .replace('\\', "/")
        .replace('"', "\\\"");
    let manifest = include_str!("Cargo.toml.in").replace("$SDK", &sdk);
    fs::write(path.join("Cargo.toml"), manifest)?;
    fs::write(path.join(".gitignore"), "/target\n")?;
    fs::create_dir_all(path.join("src/bin"))?;
    fs::write(path.join("src/lib.rs"), include_str!("plugin.rs.in"))?;
    fs::write(
        path.join("src/bin/editor.rs"),
        r#"fn main() -> anyhow::Result<()> {
    let project = tileink_runtime::project::Project::open(env!("CARGO_MANIFEST_DIR"))?;
    tileink_viewer::run_project::<game_project::Game>(project)
}
"#,
    )?;
    fs::write(
        path.join("src/bin/game.rs"),
        r#"fn main() -> anyhow::Result<bevy_app::AppExit> {
    tileink_runtime::project::Project::runtime(std::path::Path::new(env!("CARGO_MANIFEST_DIR")))?.run::<game_project::Game>()
}
"#,
    )?;
    Ok(())
}
