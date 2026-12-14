//! Import through Studio so the saved hierarchy, material table and game
//! components use the same IDs as an interactive import.
use anyhow::{Result, ensure};
use bevy_reflect::TypePath;
use breakwater::*;
use serde_json::json;
use std::path::{Path, PathBuf};
use tileink_runtime::{
    bevy_tileink::{Filter, Weather},
    editor::Loaded,
    project::Project,
};

fn main() -> Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let path = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("scenes/harbor.tkscene"));
    ensure!(!path.exists(), "refusing to overwrite an edited level");
    std::fs::create_dir_all(root.join("scenes"))?;
    let mut s =
        Loaded::open_with(root.join("assets/Harbor.glb"), Project::catalog::<Game>()?)?.activate();
    let mut hero = None;
    for i in 0..s.scene.len() {
        s.selected = i;
        let at = s.scene.pose(i).translation;
        match s.scene.name(i) {
            "Launch" => {
                hero = Some(i);
                s.add_component(Pilot::type_path())?;
            }
            "Home port" | "Island" => s.add_component(Shore::type_path())?,
            "Ferry" => s.write_component(
                Ferry::type_path(),
                Some(json!({"speed":7.0+at.z.abs()*0.005})),
            )?,
            "Sleeve" => s.write_component(Arm::type_path(), Some(json!({"side":at.x.signum()})))?,
            _ => {}
        }
    }
    s.selected = hero.ok_or_else(|| anyhow::anyhow!("missing launch"))?;
    s.game_view.camera = Some(camera(s.scene.pose(s.selected).translation, 0.));
    let cfg = &mut s.settings;
    cfg.filter = Filter::Taa;
    cfg.sky = true;
    cfg.intensity = 6.5;
    cfg.environment = 1.3;
    cfg.weather = Weather {
        hour: 9.7,
        day_seconds: 720.,
        coverage: 0.47,
        fog: 0.0025,
        night_light: 0.14,
        ..Default::default()
    };
    cfg.ocean.enabled = true;
    cfg.ocean.wind_speed = 4.2;
    cfg.ocean.fetch = 2600.;
    cfg.effects.gtao = 0.4;
    cfg.effects.reflections = 0.75;
    cfg.effects.bloom = 0.08;
    cfg.shadows = true;
    cfg.cascades = true;
    cfg.shadow_quality.resolution = 2048;
    cfg.shadow_quality.atlas_limit = 4096;
    cfg.shadow_quality.virtual_pages = true;
    cfg.lod = 1.;
    s.game_view.filter = cfg.filter;
    s.game_view.effects = cfg.effects;
    s.save_scene(path)
}
