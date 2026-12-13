//! Native, typed Inspector controls. Values commit on Enter, so intermediate
//! strings such as "-" never invalidate a transform or a reflected component.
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
fn short(path: &str) -> &str {
    path.rsplit("::").next().unwrap_or(path)
}
fn row(root: &mut Rect, label: &mut Text, title: &str, p: &Panel, width: f32) {
    root.flex_direction(flex_row())
        .align_items(align_center())
        .gap(px(4.))
        .height(px(32.))
        .flex_shrink(0.);
    label
        .text(title.to_owned())
        .family(FONT_FAMILY)
        .font_size(12.)
        .line_height(17.)
        .color(p.theme.tokens.get_val().muted_foreground)
        .width(px(width))
        .flex_shrink(0.);
}
fn submit(p: &Panel, apply: impl Fn(&Panel, &str) -> Result<()> + 'static) -> InputEvents {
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
    fn field(
        &self,
        label: String,
        value: String,
        apply: impl Fn(&Panel, &str) -> Result<()> + 'static,
    ) -> Result<()> {
        let panel = self.clone();
        self.inspector.push_with::<Entry, _>(move |item, ctx| {
            row(&mut item.row, &mut item.label, &label, &panel, 100.);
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
            item.input
                .flex_grow(1.)
                .min_width(px(0.))
                .automation_id(label);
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
        let (x, y, z) = pose.rotation.to_euler(EulerRot::XYZ);
        let rows = [
            ("Position", pose.translation.to_array()),
            ("Rotation", [x, y, z].map(f32::to_degrees)),
            ("Scale", pose.scale.to_array()),
        ];
        self.section("Local transform")?;
        for (which, (title, values)) in rows.into_iter().enumerate() {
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
                            ensure!(
                                value.is_finite()
                                    && value.abs() <= 1e8
                                    && (which != 2 || value.abs() > 1e-6),
                                "out of range"
                            );
                            let mut next = pose;
                            match which {
                                0 => next.translation[j] = value,
                                1 => {
                                    let mut a = values;
                                    a[j] = value;
                                    let [x, y, z] = a.map(f32::to_radians);
                                    next.rotation = Quat::from_euler(EulerRot::XYZ, x, y, z);
                                }
                                _ => next.scale[j] = value,
                            }
                            p.change(None, false, |s| s.scene.set_pose(i, next));
                            p.inspect()
                        }),
                    )?;
                    input
                        .width(px(55.))
                        .min_width(px(0.))
                        .flex_grow(1.)
                        .automation_id(id);
                }
                Ok(())
            })?;
        }
        self.button(&self.inspector, "Reset transform", false, move |p| {
            p.change(None, false, |s| {
                let local = s.model.nodes[s.scene.object(i).source].local;
                s.scene
                    .set_pose(i, bevy_transform::components::Transform::from_matrix(local));
            });
            p.inspect()
        })?;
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
            p.component.set(None);
            p.part.set(0);
            p.tab.set(3);
            p.inspect()
        })?;
        self.caption(&self.inspector, State::new("Enter to apply a field".into()))?;
        Ok(())
    }
    fn component_list(&self, paths: &[&'static str], add: bool) -> Result<()> {
        let start = self.pagination(paths.len(), if add { 10 } else { 3 })?;
        for &path in paths.iter().skip(start).take(if add { 10 } else { 3 }) {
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
                p.part.set(0);
                p.component.set(Some(path));
                p.inspect()
            })?;
        }
        Ok(())
    }
    fn pagination(&self, count: usize, size: usize) -> Result<usize> {
        let pages = count.div_ceil(size).max(1);
        let page = self.part.get().min(pages - 1);
        if pages > 1 {
            self.button(
                &self.inspector,
                format!("Page {} / {}   ·   Next", page + 1, pages),
                false,
                move |p| {
                    p.part.set((page + 1) % pages);
                    p.inspect()
                },
            )?;
        }
        Ok(page * size)
    }
    pub fn component_fields(&self, s: &Studio) -> Result<()> {
        let items = s.scene.components(s.selected);
        self.button(&self.inspector, "Back to entity", false, |p| {
            p.tab.set(1);
            p.part.set(0);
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
        self.section(short(path))?;
        let mut entries = Vec::new();
        collect(
            s.scene.catalog().type_info(path),
            &items[path],
            String::new(),
            String::new(),
            &mut entries,
        );
        let start = self.pagination(entries.len(), 7)?;
        for (label, pointer, value) in entries.into_iter().skip(start).take(7) {
            let title = if label.is_empty() {
                "Value".to_owned()
            } else {
                label
            };
            if let Some(flag) = value.as_bool() {
                self.button(
                    &self.inspector,
                    format!("{title}    {}", if flag { "On" } else { "Off" }),
                    flag,
                    move |p| p.apply_field(path, &pointer, Value::Bool(!flag)),
                )?;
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
        self.caption(
            &self.inspector,
            State::new("Enter to apply   ·   Collections use JSON".into()),
        )?;
        self.button(&self.inspector, "Remove component", false, move |p| {
            p.studio.borrow_mut().write_component(path, None)?;
            p.update_title();
            p.navigate(|_| {});
            p.tab.set(1);
            p.part.set(0);
            p.inspect()
        })
    }
    fn apply_field(&self, path: &str, pointer: &str, value: Value) -> Result<()> {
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
