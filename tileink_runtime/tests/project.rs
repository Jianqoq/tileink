use bevy_app::{App, Plugin, Update};
use bevy_ecs::prelude::*;
use bevy_reflect::{Reflect, TypePath};
use tileink_runtime::{
    editor::{Components, Loaded},
    project::{FILE, GameProject, Project},
};

#[derive(Default)]
struct Logic;
#[derive(Reflect, Component, Default)]
#[reflect(Component)]
struct Score {
    value: i32,
}
impl GameProject for Logic {
    fn register(c: &mut Components) -> anyhow::Result<()> {
        c.register::<Score>()
    }
}
impl Plugin for Logic {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, |mut q: Query<&mut Score>| {
            for mut s in &mut q {
                s.value += 1;
            }
        });
    }
}

#[test]
fn authored_project_component_reaches_both_game_hosts() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let p = Project::create(dir.path().join("Example Game"))?;
    let manifest = std::fs::read_to_string(p.root.join("Cargo.toml"))?;
    assert!(
        !manifest.contains("//?/"),
        "Cargo rejects verbatim Windows paths"
    );
    assert_eq!(p.name, "Example Game");
    assert!(p.root.join("src/bin/editor.rs").is_file());
    assert!(p.root.join("src/bin/game.rs").is_file());
    assert!(Project::create(&p.root).is_err());
    let mut s = p.load::<Logic>()?.activate();
    s.add_component(Score::type_path())?;
    s.save_scene(&p.scene)?;
    assert!(Loaded::open(&p.scene).is_err());
    let s = Project::open(p.root.join(FILE))?
        .load::<Logic>()?
        .activate();
    let mut app = s.game_app();
    app.update();
    let w = app.world_mut();
    assert_eq!(w.query::<&Score>().single(w)?.value, 1);
    assert_eq!(
        s.scene.components(s.selected)[Score::type_path()]["value"],
        0
    );
    Ok(())
}

#[test]
fn manifest_rejects_outside_paths_and_unsupported_versions() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let p = Project::create(dir.path().join("Game"))?;
    let file = p.root.join(FILE);
    let original = std::fs::read_to_string(&file)?;
    for change in [
        original.replace("\"assets\",", "\"..\","),
        original.replace("\"version\": 1", "\"version\": 2"),
    ] {
        std::fs::write(&file, change)?;
        assert!(Project::open(&file).is_err());
    }
    Ok(())
}
