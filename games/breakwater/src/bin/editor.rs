fn main() -> anyhow::Result<()> {
    let project = tileink_runtime::project::Project::open(env!("CARGO_MANIFEST_DIR"))?;
    tileink_viewer::run_project::<breakwater::Game>(project)
}
