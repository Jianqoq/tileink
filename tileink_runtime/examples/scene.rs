//! Launch the same .tkscene used by Studio with a standalone Bevy runner.
use bevy_app::{AppExit, Update};
use bevy_ecs::prelude::*;
use bevy_tileink::{desktop::DesktopPlugin, window::Presented};
use tileink_runtime::{editor::Loaded, studio::Studio};
fn main() -> anyhow::Result<AppExit> {
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    let smoke = args.iter().any(|a| a == "--smoke");
    let mut studio = match args.iter().find(|s| !s.to_string_lossy().starts_with("--")) {
        Some(path) => Loaded::open(path)?.activate(),
        None => Studio::default(),
    };
    studio.prepare_view([960, 640]);
    let mut app = studio.game_app();
    drop(studio);
    app.add_plugins(DesktopPlugin {
        title: "Tileink · Game".into(),
        validation: smoke,
    });
    if smoke {
        app.add_systems(
            Update,
            |stats: Res<Presented>, mut exit: MessageWriter<AppExit>, mut tries: Local<u32>| {
                *tries += 1;
                if stats.frames >= 8 {
                    println!("Game rendered {} frames · {}", stats.frames, stats.stats);
                    exit.write(AppExit::Success);
                } else if *tries > 120 {
                    panic!("no game frame was presented");
                }
            },
        );
    }
    Ok(app.run())
}
