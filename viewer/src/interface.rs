//! The UI inspector is authored around layout and interaction, while the
//! scene still owns a single reflected UiNode for save, undo and playback.
pub(crate) mod colors;
mod widgets;
use crate::panel::Panel;
use anyhow::{Context, Result, ensure};
use colors::Ink;
use serde_json::{Value, json};
use tileink_runtime::{
    bevy_tileink::ui::{Flow, UiNode},
    editor::ui,
    studio::Studio,
};

#[derive(Clone, Copy, Default, PartialEq)]
pub(crate) enum Page {
    #[default]
    Main,
    Custom,
}

fn choices(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter().map(|&(v, n)| (v.into(), n.into())).collect()
}

fn anchor_name(v: [f32; 2]) -> Option<usize> {
    (0..9).find(|&i| anchor(i) == v)
}
fn anchor(i: usize) -> [f32; 2] {
    [(i % 3) as f32 * 0.5, (i / 3) as f32 * 0.5]
}
const ANCHORS: [&str; 9] = [
    "Top left",
    "Top center",
    "Top right",
    "Middle left",
    "Center",
    "Middle right",
    "Bottom left",
    "Bottom center",
    "Bottom right",
];

impl Panel {
    fn ui_write(&self, path: &str, value: Value) -> Result<()> {
        self.apply_field(ui::path(), path, value)
    }
    pub fn ui_inspector(&self, s: &Studio) -> Result<()> {
        let n = s
            .scene
            .world()
            .get::<UiNode>(s.scene.entity(s.selected))
            .context("missing UI element")?;
        let inks = [
            (Ink::Fill, n.background),
            (Ink::Text, n.foreground),
            (Ink::Accent, n.accent),
        ];
        self.group("Content")?;
        self.field("Text".into(), n.text.clone(), |p, text| {
            p.ui_write("/text", json!(text))
        })?;
        let mut actions: Vec<_> = s
            .scene
            .catalog()
            .ui_actions()
            .map(|(id, title)| (id.to_string(), title.to_string()))
            .collect();
        let custom =
            self.interface.get() == Page::Custom || !actions.iter().any(|(id, _)| id == &n.action);
        actions.push(("tileink.custom".into(), "Custom event…".into()));
        self.choice(
            "On click",
            if custom { "tileink.custom" } else { &n.action },
            actions,
            |p, key| {
                if key == "tileink.custom" {
                    return p.ui_page(Page::Custom);
                }
                p.interface.set(Page::Main);
                p.ui_write("/action", json!(key))
            },
        )?;
        if custom {
            self.field("Event name".into(), n.action.clone(), |p, value| {
                let id = value.trim();
                ensure!(
                    !id.is_empty() && !id.starts_with("tileink."),
                    "choose a non-reserved event name"
                );
                p.interface.set(Page::Main);
                p.ui_write("/action", json!(id))
            })?;
        }
        self.flags(n.visible, n.enabled)?;
        self.group("Layout")?;
        let current = anchor_name(n.anchor).map_or("custom".into(), |i| i.to_string());
        let mut presets: Vec<_> = ANCHORS
            .iter()
            .enumerate()
            .map(|(i, &s)| (i.to_string(), s.into()))
            .collect();
        if current == "custom" {
            presets.push((current.clone(), "Custom".into()));
        }
        self.choice("Anchor", &current, presets, |p, key| {
            if let Ok(i) = key.parse::<usize>() {
                p.ui_write("/anchor", json!(anchor(i)))?;
            }
            Ok(())
        })?;
        self.pair("Position", "offset", ["X", "Y"], n.offset)?;
        self.pair("Size", "size", ["W", "H"], n.size)?;
        self.choice(
            "Space",
            if n.world_space { "world" } else { "screen" },
            choices(&[("screen", "Screen"), ("world", "World")]),
            |p, v| p.ui_write("/world_space", json!(v == "world")),
        )?;
        if n.world_space {
            self.numeric("Pixels / unit", "/pixels_per_unit", n.pixels_per_unit)?;
        }
        self.group("Appearance")?;
        for (ink, rgba) in inks {
            self.swatch(ink, rgba)?;
        }
        self.numeric("Radius", "/radius", n.radius)?;
        self.group("Typography")?;
        self.field("Font family".into(), n.font.clone(), |p, text| {
            p.ui_write("/font", json!(text))
        })?;
        self.numeric("Font size", "/font_size", n.font_size)?;
        self.group("Container")?;
        let flow = match n.children {
            Flow::Overlay => "Overlay",
            Flow::Row => "Row",
            Flow::Column => "Column",
        };
        self.choice(
            "Flow",
            flow,
            choices(&[
                ("Overlay", "Overlay"),
                ("Row", "Horizontal"),
                ("Column", "Vertical"),
            ]),
            |p, s| p.ui_write("/children", json!(s)),
        )?;
        self.numeric("Padding", "/padding", n.padding)?;
        if n.children != Flow::Overlay {
            self.numeric("Gap", "/gap", n.gap)?;
        }
        self.group("Constraints")?;
        self.pair("Anchor", "anchor", ["X", "Y"], n.anchor)?;
        self.pair("Pivot", "pivot", ["X", "Y"], n.pivot)?;
        self.pair("Stretch", "stretch", ["X", "Y"], n.stretch)?;
        self.field("Layer order".into(), n.order.to_string(), |p, v| {
            p.ui_write("/order", json!(v.trim().parse::<i32>()?))
        })?;
        self.choice(
            "Progress",
            if n.progress < 0. { "off" } else { "on" },
            choices(&[("off", "Hidden"), ("on", "Show fill")]),
            |p, key| p.ui_write("/progress", json!(if key == "on" { 0.5 } else { -1. })),
        )?;
        if n.progress >= 0. {
            self.numeric("Fill (0–1)", "/progress", n.progress)?;
        }
        self.remove_component(ui::path())
    }
}

#[test]
fn presets_do_not_quantize_custom_anchors() {
    for i in 0..9 {
        assert_eq!(anchor_name(anchor(i)), Some(i));
    }
    assert_eq!(anchor_name([0.3, 0.9]), None);
    assert_eq!(widgets::number(-0.), "0");
    assert!(widgets::parsed("NaN").is_err());
    assert_eq!(widgets::parsed(" -42.5 ").unwrap(), json!(-42.5));
}
