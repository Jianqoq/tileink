//! Import the generated GLB into Studio's real scene document and attach
//! editable gameplay components. This tool never overwrites an existing scene.
use anyhow::{Context, Result};
use bevy_reflect::TypePath;
use bevy_transform::components::Transform;
use cloudstep::*;
use glam::{Quat, Vec3};
use std::path::Path;
use tileink_runtime::{
    editor::{Batch, Kind, Loaded},
    physics::PhysicsBody,
    project::Project,
    studio::Studio,
    timeline::{Animator, path},
};
fn main() -> anyhow::Result<()> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let file = dir.join("scenes/summit.tkscene");
    anyhow::ensure!(!file.exists(), "choose a new scene before regenerating");
    let mut s =
        Loaded::open_with(dir.join("assets/Garden.glb"), Project::catalog::<Game>()?)?.activate();
    for i in 0..s.scene.len() {
        let name = s.scene.name(i).to_string();
        if let Some(n) = name
            .strip_prefix("Isle ")
            .or_else(|| name.strip_prefix("Garden "))
            .or_else(|| name.strip_prefix("Prism "))
        {
            night_shift(&mut s, i, n.parse()?)?;
        } else if name == "Summit" {
            night_shift(&mut s, i, 6)?;
        }
        let tag = match name.split_whitespace().next().unwrap_or("") {
            "Pip" => Pilot::type_path(),
            "Prism" => Prism::type_path(),
            "Summit" => Summit::type_path(),
            "Isle" => Island::type_path(),
            "Arm" | "Leg" => Limb::type_path(),
            _ => continue,
        };
        s.selected = i;
        s.add_component(tag)?;
        if matches!(name.as_str(), "Arm L" | "Leg R") {
            let mut data = s.scene.components(i).remove(tag).unwrap();
            data["reverse"] = true.into();
            s.write_component(tag, Some(data))?;
        }
    }
    for (isle, side) in [(1, 1.), (3, -1.), (5, 1.)] {
        let name = format!("Isle {isle}");
        let id = (0..s.scene.len())
            .find(|&i| s.scene.name(i) == name)
            .context("missing island")?;
        let pos = s.scene.pose(id).translation + Vec3::new(side * 1.05, 1.1, 0.36);
        guard(&mut s, pos, isle)?;
    }
    wave(&mut s)?;
    s.selected = 0;
    s.game_view.camera = Some(camera(s.scene.pose(0).translation));
    s.settings.contact = 0.006;
    s.settings.environment = 1.05;
    s.settings.intensity = 5.6;
    s.settings.cascades = true;
    s.settings.direction = -0.85;
    s.save_scene(&file)
}

// All new meshes are normal Studio objects. They can be moved, recolored and
// animated by editing the project without regenerating the source GLB.
fn part(
    s: &mut Studio,
    parent: Option<usize>,
    kind: Kind,
    name: &str,
    pose: Transform,
    color: &str,
) -> Result<usize> {
    let slot = s
        .model
        .material_names
        .iter()
        .position(|n| n == color)
        .context("missing swatch")?;
    s.create(kind, parent)?;
    let index = s.selected;
    s.scene.rename(index, name);
    s.scene.set_pose(index, pose);
    s.batch(&[index], Batch::Material(Some(slot)))?;
    Ok(index)
}
fn night_shift(s: &mut Studio, id: usize, isle: usize) -> Result<()> {
    if isle == 0 {
        return Ok(());
    }
    let offsets = [
        [3.3, 0.3, -2.1],
        [-1.4, 0.05, -4.1],
        [-4.8, 0.23, -6.6],
        [0.55, -0.23, -8.7],
        [4.4, 0.1, -10.7],
        [0., 0.55, -13.2],
    ];
    let tag = NightShift::type_path();
    s.selected = id;
    s.add_component(tag)?;
    s.write_component(
        tag,
        Some(serde_json::json!({"offset":offsets.get(isle-1).context("unmapped island")?})),
    )
}
fn guard(s: &mut Studio, position: Vec3, isle: usize) -> Result<()> {
    let id = part(
        s,
        None,
        Kind::Sphere,
        "Cloud guardian",
        Transform::from_translation(position),
        "Vermilion",
    )?;
    night_shift(s, id, isle)?;
    s.add_component(Guard::type_path())?;
    let tag = PhysicsBody::type_path();
    s.add_component(tag)?;
    let mut data = s.scene.components(id).remove(tag).unwrap();
    data["mode"] = "Kinematic".into();
    data["shape"] = "Sphere".into();
    s.write_component(tag, Some(data))?;
    part(
        s,
        Some(id),
        Kind::Sphere,
        "Mask",
        Transform::from_xyz(0., 0., 0.27).with_scale(Vec3::new(0.92, 0.58, 0.54)),
        "Indigo",
    )?;
    for sign in [-1., 1.] {
        part(
            s,
            Some(id),
            Kind::Sphere,
            "Eye",
            Transform::from_xyz(sign * 0.165, 0., 0.51).with_scale(Vec3::new(0.105, 0.19, 0.09)),
            "Sunlight",
        )?;
        let wing =
            Transform::from_xyz(sign * 0.61, 0.07, 0.).with_scale(Vec3::new(0.58, 0.18, 0.42));
        part(s, Some(id), Kind::Sphere, "Fin", wing, "Sunlight")?;
        let mut animator = Animator::default();
        let track = &mut animator.tracks[0];
        track.name = "Hover".into();
        track.duration = 0.55;
        for (time, angle) in [(0., 0.48), (0.275, -0.48), (0.55, 0.48)] {
            track.record(
                time,
                wing.with_rotation(Quat::from_rotation_z(sign * angle)),
            );
        }
        s.write_component(path(), Some(serde_json::to_value(animator)?))?;
    }
    Ok(())
}
fn wave(s: &mut Studio) -> Result<()> {
    s.create(Kind::Empty, None)?;
    let parent = s.selected;
    s.scene.rename(parent, "Echo pulse");
    s.add_component(Pulse::type_path())?;
    s.scene.toggle(parent);
    for i in 0..20 {
        let rot = Quat::from_rotation_y(i as f32 * std::f32::consts::TAU / 20.);
        let pose = Transform::from_translation(rot * Vec3::Z)
            .with_rotation(rot)
            .with_scale(Vec3::new(0.27, 0.14, 0.065));
        part(
            s,
            Some(parent),
            Kind::Cube,
            "Echo arc",
            pose,
            if i % 5 == 0 { "Sunlight" } else { "Aqua" },
        )?;
    }
    Ok(())
}
