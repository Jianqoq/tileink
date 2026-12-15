fn main() -> anyhow::Result<bevy_app::AppExit> {
    let mut project = tileink_runtime::project::Project::runtime(std::path::Path::new(env!(
        "CARGO_MANIFEST_DIR"
    )))?;
    if std::env::args_os().any(|s| s == "--station") {
        project.scene = project.root.join("scenes/station.tkscene");
    }
    project.run::<headland::Game>()
}
