//! Build an editable Studio document through the same import/component API
//! as the UI. Refuse to overwrite a level someone has already edited.
use anyhow::{Result, ensure};
use bevy_reflect::TypePath;
use bevy_transform::components::Transform;
use glam::{Quat, Vec2};
use serde_json::json;
use std::path::Path;
use tileink_runtime::{
    bevy_tileink::ParticleEmitter,
    editor::Loaded,
    navigation::{Obstacle, WalkSurface, Walker},
    project::Project,
    studio::Studio,
    terrain::{Brush, Terrain},
    timeline::{Animator, Branch, Marker, Track, ik::TwoBoneIk},
};
use windglass::*;

fn main() -> Result<()> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let file = std::env::args_os()
        .nth(1)
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| dir.join("scenes/valley.tkscene"));
    ensure!(
        !file.exists(),
        "move the edited scene before regenerating it"
    );
    std::fs::create_dir_all(dir.join("scenes"))?;
    let mut s =
        Loaded::open_with(dir.join("assets/Valley.glb"), Project::catalog::<Game>()?)?.activate();
    let mut hero = None;
    for i in 0..s.scene.len() {
        let name = s.scene.name(i).to_owned();
        s.selected = i;
        match name.as_str() {
            "Courier" => {
                hero = Some(i);
                s.add_component(Courier::type_path())?;
            }
            "Wisp" => s.write_component(
                Walker::type_path(),
                Some(
                    json!({"surface":0,"target":[0.,21.],"speed":10.1,"offset":1.13,"active":true}),
                ),
            )?,
            "Mira" => s.add_component(Station::type_path())?,
            "Lantern arm" => s.write_component(
                TwoBoneIk::type_path(),
                Some(json!(TwoBoneIk {
                    target: [0.645, 0.672, -0.208],
                    pole: [1., 0.68, 0.5],
                    ..Default::default()
                })),
            )?,
            "Arm L" | "Leg L" | "Leg R" | "Silk" => stride(&mut s, &name)?,
            "Wayhouse" => block(&mut s, 2.7)?,
            "Gate post" => block(&mut s, 0.6)?,
            _ if name.starts_with("Fir ") => block(&mut s, 0.45)?,
            _ if name.starts_with("Bell ") => {
                let id = name[5..].parse::<u32>()?;
                s.write_component(Station::type_path(), Some(json!({"id":id})))?;
                block(&mut s, 1.26)?;
                let tag = ParticleEmitter::type_path();
                s.add_component(tag)?;
                let mut fx = s.scene.components(i).remove(tag).unwrap();
                fx["enabled"] = false.into();
                fx["seed"] = (41 * id).into();
                fx["color"] = json!([0.15, 1., 0.81]);
                fx["velocity"] = json!([0., 3., 0.]);
                fx["spread"] = json!(0.92);
                fx["lifetime"] = json!(2.6);
                fx["gravity"] = json!(0.1);
                fx["trail"] = json!(0.115);
                s.write_component(tag, Some(fx))?;
            }
            _ => {}
        }
    }
    s.add_terrain(valley()?)?;
    s.scene.set_pose(s.selected, Transform::IDENTITY);
    s.scene.update();
    s.add_component(WalkSurface::type_path())?;
    s.selected = hero.ok_or_else(|| anyhow::anyhow!("Courier not found"))?;
    let at = s.scene.pose(s.selected).translation;
    s.game_view.camera = Some(camera(at));
    s.settings.contact = 0.003;
    s.settings.sky = true;
    s.settings.elevation = 0.62;
    s.settings.environment = 1.5;
    s.settings.intensity = 5.5;
    s.settings.cascades = true;
    let quality = &mut s.settings.shadow_quality;
    quality.resolution = 2048;
    quality.atlas_limit = 4096;
    quality.angular_radius = 0.014;
    quality.transition = 0.13;
    quality.contact_length = 0.12;
    s.settings.effects.gtao = 0.45;
    s.settings.effects.fog = 0.001;
    s.game_view.effects = s.settings.effects;
    s.settings.direction = -0.85;
    s.save_scene(file)
}
fn block(s: &mut Studio, radius: f32) -> Result<()> {
    s.write_component(Obstacle::type_path(), Some(json!({"radius":radius})))
}
fn stride(s: &mut Studio, name: &str) -> Result<()> {
    let base = s.scene.pose(s.selected);
    let mut a = Animator::default();
    let idle = &mut a.tracks[0];
    idle.duration = 0.64;
    idle.record(0., base);
    idle.blend.push(Branch {
        threshold: 1.,
        track: 1,
    });
    if name == "Leg R" {
        for time in [0.16, 0.48] {
            idle.markers.push(Marker {
                time,
                name: "Footfall".into(),
            });
        }
    }
    let mut run = Track::new("Stride".into());
    run.duration = idle.duration;
    for (time, k) in [(0., 1.), (0.32, -1.), (0.64, 1.)] {
        let angle = match name {
            "Leg L" => -0.69 * k,
            "Silk" => 0.28 + 0.18 * k,
            _ => 0.69 * k,
        };
        run.record(
            time,
            Transform {
                rotation: Quat::from_rotation_x(angle),
                ..base
            },
        );
    }
    a.tracks.push(run);
    a.validate()?;
    s.write_component(Animator::type_path(), Some(json!(a)))
}
fn valley() -> Result<Terrain> {
    let mut t = Terrain::new(128, 112, 173)?;
    t.generate(|p| {
        let rim = (p.length() - 32.).clamp(0., 30.);
        rim * (0.397 + 0.13 * (p.x * 0.19).cos() + 0.084 * (p.y * 0.36).sin())
    })?;
    for i in 0..34 {
        let at = Vec2::from_angle(i as f32 * 2.4) * (34. + (i % 5) as f32 * 3.);
        t.dab(at, Brush::Stone, 9., 0.93)?;
        t.dab(at, Brush::Forest, 7., 0.54)?;
    }
    for end in [
        Vec2::new(0., -22.),
        Vec2::new(-26., 3.),
        Vec2::new(26., 3.),
        Vec2::new(0., 24.),
    ] {
        let start = Vec2::new(0., 3.);
        for i in 0..=30 {
            t.dab(start.lerp(end, i as f32 / 30.), Brush::Sand, 2.76, 0.92)?;
        }
        t.dab(end, Brush::Sand, 4.8, 1.)?;
    }
    Ok(t)
}
