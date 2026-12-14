//! Native, typed Inspector controls. Values commit on Enter, so intermediate
//! strings such as "-" never invalidate a transform or a reflected component.
pub(crate) mod particles;
mod physics;
use crate::panel::Panel;
use anyhow::{Context, Result, ensure};
use gfx_ui::{
    build::Widget,
    elements::{Rect, Text},
    layout::StyleExt,
    macros::component,
    prelude::*,
    var::State,
};
use gfx_ui_shadcn::{
    input::{Input, InputEvents, InputProps, InputState},
    theme::FONT_FAMILY,
};
use glam::{EulerRot, Quat};
use serde_json::Value;
use std::rc::Rc;
use tileink_runtime::studio::Studio;

#[component(hierarchy:row {label x a y b z c})]
struct Triple {
    #[child]
    row: Rect,
    #[child]
    label: Text,
    #[child]
    x: Text,
    #[child]
    a: Input,
    #[child]
    y: Text,
    #[child]
    b: Input,
    #[child]
    z: Text,
    #[child]
    c: Input,
}
#[component(hierarchy:row {label input})]
struct Entry {
    #[child]
    row: Rect,
    #[child]
    label: Text,
    #[child]
    input: Input,
}
// Inspector labels, editable text, placeholders and the caret use the same
// metrics. Changing just the outer rectangle clips selection and IME text.
pub(crate) const FIELD_HEIGHT: f32 = 26.;
pub(crate) const FIELD_FONT: f32 = 12.;
pub(crate) const FIELD_LINE: f32 = 16.;
pub(crate) fn compact(input: &mut Input) {
    input.height(px(FIELD_HEIGHT));
    input
        .root
        .surface
        .pad_left(px(8.))
        .pad_right(px(8.))
        .pad_top(px(2.))
        .pad_bottom(px(2.));
    for text in [&mut input.root.text, &mut input.root.placeholder] {
        text.font_size(FIELD_FONT).line_height(FIELD_LINE);
    }
}
fn short(path: &str) -> &str {
    path.rsplit("::").next().unwrap_or(path)
}
pub(crate) fn row(root: &mut Rect, label: &mut Text, title: &str, p: &Panel, width: f32) {
    root.flex_direction(flex_row())
        .align_items(align_center())
        .gap(px(4.))
        .height(px(FIELD_HEIGHT))
        .flex_shrink(0.);
    label
        .text(title.to_owned())
        .family(FONT_FAMILY)
        .font_size(FIELD_FONT)
        .line_height(FIELD_LINE)
        .color(p.theme.tokens.get_val().muted_foreground)
        .width(px(width))
        .flex_shrink(0.);
}
pub(crate) fn submit(
    p: &Panel,
    apply: impl Fn(&Panel, &str) -> Result<()> + 'static,
) -> InputEvents {
    let p = p.clone();
    InputEvents {
        on_submit: Some(Rc::new(move |text| {
            if let Err(error) = apply(&p, text) {
                p.status.set(format!("Invalid value · {error}"));
            }
            Ok(())
        })),
        ..Default::default()
    }
}
impl Panel {
    pub(crate) fn field(
        &self,
        label: String,
        value: String,
        apply: impl Fn(&Panel, &str) -> Result<()> + 'static,
    ) -> Result<()> {
        let panel = self.clone();
        self.inspector.push_with::<Entry, _>(move |item, ctx| {
            row(
                &mut item.row,
                &mut item.label,
                &label,
                &panel,
                if panel.tab.get() == 3
                    && panel.component.get() == Some(tileink_runtime::editor::ui::path())
                {
                    86.
                } else {
                    100.
                },
            );
            item.input.configure(
                ctx,
                &panel.theme,
                &InputState::new(value),
                InputProps {
                    accessible_name: &label,
                    ..Default::default()
                },
                submit(&panel, apply),
            )?;
            compact(&mut item.input);
            item.input
                .flex_grow(1.)
                .min_width(px(0.))
                .automation_id(label);
            Ok(())
        })?;
        Ok(())
    }
    pub(crate) fn pose_fields(
        &self,
        pose: bevy_transform::components::Transform,
        apply: impl Fn(&Panel, bevy_transform::components::Transform) -> Result<()> + Copy + 'static,
    ) -> Result<()> {
        let (x, y, z) = pose.rotation.to_euler(EulerRot::XYZ);
        let rows = [
            ("Position", pose.translation.to_array()),
            ("Rotation", [x, y, z].map(f32::to_degrees)),
            ("Scale", pose.scale.to_array()),
        ];
        for (which, (title, values)) in rows.into_iter().enumerate() {
            self.vector_fields(title, values, move |p, v, j| {
                let mut next = pose;
                match which {
                    0 => next.translation = v.into(),
                    1 => {
                        let [x, y, z] = v.map(f32::to_radians);
                        next.rotation = Quat::from_euler(EulerRot::XYZ, x, y, z);
                    }
                    _ => {
                        ensure!(v[j].abs() > 1e-6, "nonzero scale required");
                        next.scale = v.into();
                    }
                }
                apply(p, next)
            })?;
        }
        Ok(())
    }
    pub(crate) fn vector_fields(
        &self,
        title: &'static str,
        values: [f32; 3],
        apply: impl Fn(&Panel, [f32; 3], usize) -> Result<()> + Copy + 'static,
    ) -> Result<()> {
        let panel = self.clone();
        self.inspector.push_with::<Triple, _>(move |item, ctx| {
            row(&mut item.row, &mut item.label, title, &panel, 54.);
            for (j, (axis, input)) in [
                (&mut item.x, &mut item.a),
                (&mut item.y, &mut item.b),
                (&mut item.z, &mut item.c),
            ]
            .into_iter()
            .enumerate()
            {
                let name = ["X", "Y", "Z"][j];
                axis.text(name.to_owned())
                    .family(FONT_FAMILY)
                    .font_size(11.)
                    .color(crate::chrome::AXES[j])
                    .flex_shrink(0.);
                let id = format!("{title} {name}");
                let v = if values[j].abs() < 0.0005 {
                    0.
                } else {
                    values[j]
                };
                input.configure(
                    ctx,
                    &panel.theme,
                    &InputState::new(format!("{v:.3}")),
                    InputProps {
                        accessible_name: &id,
                        ..Default::default()
                    },
                    submit(&panel, move |p, text| {
                        let value: f32 = text.trim().parse()?;
                        ensure!(value.is_finite() && value.abs() <= 1e8, "out of range");
                        let mut input = values;
                        input[j] = value;
                        apply(p, input, j)
                    }),
                )?;
                compact(input);
                input
                    .width(px(55.))
                    .min_width(px(0.))
                    .flex_grow(1.)
                    .automation_id(id);
            }
            Ok(())
        })?;
        Ok(())
    }
    pub fn transform_fields(&self, s: &Studio) -> Result<()> {
        let i = s.selected;
        self.field("Name".into(), s.scene.name(i).into(), move |p, text| {
            let name = text.trim();
            ensure!(
                !name.is_empty() && name.len() <= 1024,
                "enter a shorter, nonempty name"
            );
            p.change(None, false, |s| s.scene.rename(i, name));
            p.select(i)
        })?;
        let pose = s.scene.pose(i);
        self.section("Local transform")?;
        self.pose_fields(pose, move |p, next| {
            p.change(None, false, |s| s.scene.set_pose(i, next));
            p.inspect()
        })?;
        self.button(&self.inspector, "Reset transform", false, move |p| {
            p.change(None, false, |s| {
                let local = s.model.nodes[s.scene.object(i).source].local;
                s.scene
                    .set_pose(i, bevy_transform::components::Transform::from_matrix(local));
            });
            p.inspect()
        })?;
        if !s.model.rigs.is_empty() || crate::timeline::skeleton::controller(s).is_some() {
            self.bone_toggle()?;
        }
        self.terrain_fields(s)?;
        self.material_card(s)?;
        self.section("Components")?;
        let attached = s.scene.components(i);
        let keys = s
            .scene
            .catalog()
            .paths()
            .filter(|path| attached.contains_key(*path))
            .collect::<Vec<_>>();
        self.component_list(&keys, false)?;
        self.button(&self.inspector, "Add component", true, |p| {
            p.interface.set(Default::default());
            p.component.set(None);
            p.scroll.scroll_to(0., 0.)?;
            p.tab.set(3);
            p.inspect()
        })?;
        Ok(())
    }
    fn component_list(&self, paths: &[&'static str], add: bool) -> Result<()> {
        for &path in paths {
            let label = if add {
                format!("Add {}", short(path))
            } else {
                short(path).into()
            };
            self.button(&self.inspector, label, false, move |p| {
                if add {
                    let result = p.studio.borrow_mut().add_component(path);
                    if let Err(error) = result {
                        p.status.set(error.to_string());
                        return Ok(());
                    }
                    p.update_title();
                    p.navigate(|_| {});
                }
                p.tab.set(3);
                p.component.set(Some(path));
                p.interface.set(Default::default());
                p.inspector_tabs()?;
                p.inspect()
            })?;
        }
        Ok(())
    }
    pub fn component_fields(&self, s: &Studio) -> Result<()> {
        let items = s.scene.components(s.selected);
        let widget = tileink_runtime::editor::ui::path();
        if self.component.get() == Some(widget) && items.contains_key(widget) {
            return self.ui_inspector(s);
        }
        self.button(&self.inspector, "Back to entity", false, |p| {
            p.interface.set(Default::default());
            p.tab.set(1);
            p.inspector_tabs()?;
            p.inspect()
        })?;
        let Some(path) = self.component.get().filter(|key| items.contains_key(*key)) else {
            self.section("Add component")?;
            let keys = s
                .scene
                .catalog()
                .paths()
                .filter(|path| !items.contains_key(*path))
                .collect::<Vec<_>>();
            if keys.is_empty() {
                self.caption(
                    &self.inspector,
                    State::new("All registered components are attached".into()),
                )?;
            }
            return self.component_list(&keys, true);
        };
        if path == crate::routes::path() {
            return self.nav_fields(s);
        }
        if path == particles::path() {
            return self.emitter_fields(s);
        }
        if path == tileink_runtime::timeline::path() {
            return self.animation_fields(s);
        }
        if path == <tileink_runtime::physics::PhysicsBody as bevy_reflect::TypePath>::type_path() {
            return self.physics_fields(path, &items[path]);
        }
        if path == <tileink_runtime::timeline::ik::TwoBoneIk as bevy_reflect::TypePath>::type_path()
        {
            self.bone_toggle()?;
            if crate::timeline::skeleton::preview(s).is_none() {
                self.caption(
                    &self.inspector,
                    State::new("Select a root with two linked child bones".into()),
                )?;
            }
        }
        self.section(short(path))?;
        let mut entries = Vec::new();
        collect(
            s.scene.catalog().type_info(path),
            &items[path],
            String::new(),
            String::new(),
            &mut entries,
        );
        for (label, pointer, value) in entries {
            let title = if label.is_empty() {
                "Value".to_owned()
            } else {
                label
            };
            if path
                == <tileink_runtime::timeline::ik::TwoBoneIk as bevy_reflect::TypePath>::type_path()
                && matches!(pointer.as_str(), "/target" | "/pole")
            {
                let key = if pointer == "/target" {
                    "/target"
                } else {
                    "/pole"
                };
                self.vector_fields(
                    if pointer == "/target" {
                        "Target"
                    } else {
                        "Pole"
                    },
                    serde_json::from_value(value.clone())?,
                    move |p, v, _| p.apply_field(path, key, serde_json::json!(v)),
                )?;
                continue;
            }
            if path == crate::interface::colors::light_path() && pointer == "/color" {
                let [r, g, b]: [f32; 3] = serde_json::from_value(value.clone())?;
                self.linear_picker(crate::interface::colors::Ink::Light, [r, g, b, 1.])?;
                continue;
            }
            if let Some(flag) = value.as_bool() {
                self.flag(title, flag, move |p, v| {
                    p.apply_field(path, &pointer, Value::Bool(v))
                })?;
            } else {
                let raw = value.is_string();
                let text = value
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| value.to_string());
                self.field(title, text, move |p, input| {
                    p.apply_field(
                        path,
                        &pointer,
                        if raw {
                            Value::String(input.to_owned())
                        } else {
                            serde_json::from_str(input)?
                        },
                    )
                })?;
            }
        }
        self.remove_component(path)
    }
    pub(crate) fn remove_component(&self, path: &'static str) -> Result<()> {
        self.button(&self.inspector, "Remove component", false, move |p| {
            p.studio.borrow_mut().write_component(path, None)?;
            p.update_title();
            p.navigate(|_| {});
            p.tab.set(1);
            p.inspector_tabs()?;
            p.inspect()
        })
    }
    pub(crate) fn apply_field(&self, path: &str, pointer: &str, value: Value) -> Result<()> {
        {
            let mut s = self.studio.borrow_mut();
            let mut root = s
                .scene
                .components(s.selected)
                .remove(path)
                .context("missing component")?;
            *root.pointer_mut(pointer).context("missing field")? = value;
            if let Err(e) = s.write_component(path, Some(root)) {
                self.status.set(format!("Invalid value · {e}"));
                return Ok(());
            }
        }
        self.update_title();
        self.navigate(|_| {});
        self.inspect()
    }
}
#[test]
fn non_empty_maps_stay_editable_as_a_whole() {
    #[derive(bevy_reflect::Reflect)]
    struct Config {
        settings: std::collections::BTreeMap<String, i32>,
    }
    let value = serde_json::json!({"settings":{"a":1,"b":2}});
    let mut entries = Vec::new();
    collect(
        Some(<Config as bevy_reflect::Typed>::type_info()),
        &value,
        String::new(),
        String::new(),
        &mut entries,
    );
    assert_eq!(
        entries,
        vec![("settings".into(), "/settings".into(), &value["settings"])]
    );
}
fn collect<'a>(
    info: Option<&bevy_reflect::TypeInfo>,
    value: &'a Value,
    label: String,
    pointer: String,
    fields: &mut Vec<(String, String, &'a Value)>,
) {
    // A JSON object can represent a map or enum too. Only struct fields
    // have fixed keys suitable for independent property rows.
    if let Some(bevy_reflect::TypeInfo::Struct(schema)) = info
        && let Some(obj) = value.as_object().filter(|v| !v.is_empty())
    {
        for (key, v) in obj {
            let name = if label.is_empty() {
                key.clone()
            } else {
                format!("{label}.{key}")
            };
            let escaped = key.replace('~', "~0").replace('/', "~1");
            collect(
                schema.field(key).and_then(|f| f.type_info()),
                v,
                name,
                format!("{pointer}/{escaped}"),
                fields,
            );
        }
    } else {
        fields.push((label, pointer, value));
    }
}
