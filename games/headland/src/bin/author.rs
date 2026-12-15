//! Import through Studio so the saved hierarchy, material table and game
//! components use the same IDs as an interactive import.
use anyhow::{Result, ensure};
use bevy_reflect::TypePath;
use headland::*;
use serde_json::json;
use std::path::{Path, PathBuf};
use tileink_runtime::{
    bevy_tileink::{Filter, Weather},
    editor::{
        Loaded,
        partition::{CellLod, WorldCell},
    },
    project::Project,
};

fn main() -> Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));

    let station = std::env::args_os().any(|s| s == "--station");
    let path = std::env::args_os()
        .skip(1)
        .find(|s| s != "--station")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            root.join(if station {
                "scenes/station.tkscene"
            } else {
                "scenes/trail.tkscene"
            })
        });
    ensure!(!path.exists(), "refusing to overwrite an edited level");
    std::fs::create_dir_all(root.join("scenes"))?;
    let layer = |name: &str| root.join(format!("assets/{name}.tkscene"));
    let import = |name: &str| {
        Loaded::open_with(
            root.join(format!("assets/{name}.glb")),
            Project::catalog::<Game>()?,
        )
    };
    for name in ["Wood", "Ridge", "Outcrop", "Shelf"] {
        let dst = layer(name);
        if !dst.exists() {
            let mut stand = import(name)?.activate();
            if name == "Wood" {
                for i in 0..stand.scene.len() {
                    if stand.scene.name(i) == "Douglas fir" {
                        stand.selected = i;
                        stand.write_component(
                            Footprint::type_path(),
                            Some(json!({"width":0.26,"depth":0.26})),
                        )?;
                    }
                }
            }
            stand.save_scene(dst)?;
        }
    }
    let mut s = import("Coast")?.activate();
    let mut hero = None;
    let mut anchors = 0;
    for i in 0..s.scene.len() {
        s.selected = i;
        let at = s.scene.pose(i).translation;
        match s.scene.name(i) {
            // The terminal occupies the trail's two southern grass strips.
            // Leave their source data intact for the open-coast level.
            "Marram" if station && (-24.0..=0.0).contains(&at.z) => s.scene.toggle(i),
            "Ranger" => {
                hero = Some(i);
                s.add_component(Ranger::type_path())?;
            }
            "Knee" | "Forearm" => {
                let parent = s
                    .scene
                    .parent(i)
                    .ok_or_else(|| anyhow::anyhow!("limb has no parent"))?;
                let side = s.scene.pose(parent).translation.x.signum();
                let flex = if s.scene.name(i) == "Knee" {
                    -0.64
                } else {
                    0.4
                };
                s.write_component(Stride::type_path(), Some(json!({"side":side,"flex":flex})))?;
            }
            "Arm" | "Leg" => {
                let side = at.x.signum() * if s.scene.name(i) == "Arm" { -1.0 } else { 1.0 };
                s.write_component(Stride::type_path(), Some(json!({"side":side,"flex":0.0})))?;
            }
            "Keeper cottage" | "Boathouse" => s.write_component(
                Footprint::type_path(),
                Some(json!({"width":3.,"depth":2.33})),
            )?,
            "Fir" => s.write_component(
                Footprint::type_path(),
                Some(json!({"width":0.26,"depth":0.26})),
            )?,
            "Station" => s.add_component(Station::type_path())?,
            "Basalt" => {
                // The shoreline is visible for a long distance. Keep a continuous
                // proxy at the horizon and stream the scan around the ranger.
                s.write_component(WorldCell::type_path(),Some(json!({"scene":layer("Outcrop"),"half_size":[9.,4.,16.],"preload":7.,"margin":4.})))?;
                s.write_component(
                    CellLod::type_path(),
                    Some(json!({"scene":layer("Shelf"),"range":335.,"texture_limit":256})),
                )?;
            }
            "Stand" => {
                anchors += 1;
                s.write_component(WorldCell::type_path(), Some(json!({"scene":layer("Wood"),"half_size":[48.,24.,48.],"preload":53.,"margin":15.})))?;
                s.write_component(
                    CellLod::type_path(),
                    Some(json!({"scene":layer("Ridge"),"range":285.,"texture_limit":128})),
                )?;
            }
            _ => {}
        }
    }
    ensure!(anchors == 240, "incomplete forest");
    if station {
        use bevy_transform::components::Transform;
        // The terminal is surveyed in the same map coordinates as the coast.
        let first = s.scene.len();
        s.import(tileink_runtime::editor::Import::read(
            root.join("assets/Terminal.glb"),
        )?)?;
        let mut count = 0;
        for i in first..s.scene.len() {
            let pose = Transform::from_matrix(s.model.nodes[s.scene.object(i).source].local);
            s.scene.set_pose(i, pose);
            s.selected = i;
            match s.scene.name(i) {
                "Sea wall" | "Freight" => {
                    let (width, depth) = if s.scene.name(i) == "Freight" {
                        (0.46, 0.7)
                    } else {
                        (0.16, 8.08)
                    };
                    s.write_component(
                        Footprint::type_path(),
                        Some(json!({"width":width,"depth":depth})),
                    )?;
                }
                "Swing lamp" => {
                    let p = Pendant::at(pose.translation);
                    s.write_component(
                        Pendant::type_path(),
                        Some(json!({"anchor":p.anchor.to_array(),"phase":p.phase})),
                    )?;
                    count += 1;
                }
                _ => {}
            }
        }
        ensure!(count == 12, "terminal has missing fixtures");
        s.scene.update();
    }
    s.selected = hero.ok_or_else(|| anyhow::anyhow!("missing ranger"))?;
    let follow = camera(s.scene.pose(s.selected).translation, 0.);
    s.game_view.camera = Some(follow);
    let cfg = &mut s.settings;
    // Protect the follow target even when the farthest island changes.
    cfg.filter = Filter::Fsr;
    cfg.sky = true;
    cfg.sky_brightness = 6.5;
    cfg.weather = Weather {
        hour: 8.25,
        day_seconds: 480.,
        coverage: 0.32,
        fog: 0.006,
        night_light: 0.14,
        ..Default::default()
    };
    cfg.ocean.enabled = true;
    cfg.ocean.wind_speed = 4.2;
    cfg.ocean.fetch = 2600.;
    cfg.effects.volume_range = 180.;
    cfg.effects.bloom = 0.08;
    // Distances above select authored near and far layers. A second
    // per-mesh cut adds work and can decimate the ranger at grazing angles.
    cfg.lod = 0.;
    if station {
        cfg.weather.hour = 20.75;
        cfg.weather.night_light = 0.075;
    }
    s.game_view.filter = cfg.filter;
    s.game_view.effects = cfg.effects;
    s.save_scene(path)
}
