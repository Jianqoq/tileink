//! Import the generated GLB into Studio's real scene document and attach
//! editable gameplay components. This tool never overwrites an existing scene.
use bevy_reflect::TypePath;
use cloudstep::*;
use std::path::Path;
use tileink_runtime::{editor::Loaded, project::Project};
fn main() -> anyhow::Result<()> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let file = dir.join("scenes/garden.tkscene");
    anyhow::ensure!(!file.exists(), "choose a new scene before regenerating");
    let mut s =
        Loaded::open_with(dir.join("assets/Garden.glb"), Project::catalog::<Game>()?)?.activate();
    for i in 0..s.scene.len() {
        let name = s.scene.name(i).to_string();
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
    s.selected = 0;
    s.game_view.camera = Some(camera(s.scene.pose(0).translation));
    s.settings.contact = 0.006;
    s.settings.environment = 1.05;
    s.settings.intensity = 5.6;
    s.settings.cascades = true;
    s.settings.direction = -0.85;
    s.save_scene(&file)
}
