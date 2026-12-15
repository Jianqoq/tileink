fn main() -> anyhow::Result<()> {
    let mut project = tileink_runtime::project::Project::open(env!("CARGO_MANIFEST_DIR"))?;
    if std::env::args_os().any(|s| s == "--station") {
        project.scene = project.root.join("scenes/station.tkscene");
    }
    tileink_viewer::run_project::<headland::Game>(project)
}
