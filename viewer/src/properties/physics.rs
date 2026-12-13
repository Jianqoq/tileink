//! Keep collider dimensions and the character's movement controls together.
//! Hidden settings stay in the reflected document when changing body mode.
use crate::panel::Panel;
use anyhow::{Context, Result};
use serde_json::{Value, json};

impl Panel {
    pub(super) fn physics_fields(&self, path: &'static str, body: &Value) -> Result<()> {
        self.section("Physics body")?;
        for (label, field, options) in [
            (
                "Body",
                "mode",
                &["Static", "Dynamic", "Kinematic", "Character"][..],
            ),
            ("Collider", "shape", &["Box", "Sphere", "Capsule"][..]),
        ] {
            let key = body[field].as_str().context("missing body option")?;
            self.choice(
                label,
                key,
                options
                    .iter()
                    .map(|v| (v.to_string(), v.to_string()))
                    .collect(),
                move |p, v| p.apply_field(path, &format!("/{field}"), json!(v)),
            )?;
        }
        let value = |label: &str, field: &'static str| -> Result<()> {
            let n = body[field].as_f64().context("missing physics value")? as f32;
            self.field(label.to_owned(), n.to_string(), move |p, text| {
                let x = text.trim().parse::<f32>()?;
                p.apply_field(path, &format!("/{field}"), json!(x))
            })
        };
        match body["shape"].as_str() {
            Some("Box") => {
                value("Width", "width")?;
                value("Height", "height")?;
                value("Depth", "depth")?;
            }
            Some("Sphere") => value("Radius", "radius")?,
            _ => {
                value("Radius", "radius")?;
                value("Total height", "height")?;
            }
        }
        self.section("Surface")?;
        value("Friction", "friction")?;
        value("Bounce", "bounce")?;
        if body["mode"] == "Character" {
            self.section("Character controller")?;
            value("Speed", "speed")?;
            value("Jump speed", "jump_speed")?;
            value("Slope limit °", "slope_degrees")?;
        }
        self.remove_component(path)
    }
}
