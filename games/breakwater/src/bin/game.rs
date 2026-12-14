fn main() -> anyhow::Result<bevy_app::AppExit> {
    tileink_runtime::project::Project::runtime(std::path::Path::new(env!("CARGO_MANIFEST_DIR")))?
        .run::<breakwater::Game>()
}
