//! Launch the same .tkscene used by Studio with a standalone Bevy runner.
use bevy_app::AppExit;
use tileink_runtime::{editor::Loaded, studio::Studio};
fn main() -> anyhow::Result<AppExit> {
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    let smoke = args.iter().any(|a| a == "--smoke");
    let studio = match args.iter().find(|s| !s.to_string_lossy().starts_with("--")) {
        Some(path) => Loaded::open(path)?.activate(),
        None => Studio::default(),
    };
    tileink_runtime::game::run(studio, "Tileink · Game".into(), smoke)
}
