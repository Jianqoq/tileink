use crate::panel::Panel;
use anyhow::Result;
use gfx_ui::var::State;

use tileink::scene3d::DebugView;
use tileink_runtime::studio::Studio;

impl Panel {
    // Drag-start selection and drag-end commit can arrive in the same input
    // batch. Rebuild once, after both, or a transient select loses its queued options.
    pub fn inspect(&self) -> Result<()> {
        if let Some(tx) = self.sender.get() {
            if !self.inspect_pending.replace(true)
                && tx.send(crate::panel::Message::RefreshInspector).is_err()
            {
                self.inspect_pending.set(false);
                return self.draw_inspector();
            }
            return Ok(());
        }
        self.draw_inspector()
    }
    pub(super) fn draw_inspector(&self) -> Result<()> {
        if (self.tab.get() != 3 || self.component.get() != Some(tileink_runtime::timeline::path()))
            && self.timeline.get().preview.is_some()
        {
            self.timeline.set(Default::default());
            self.publish();
        }
        let s = self.studio.borrow();
        let side = &self.inspector;
        side.clear()?;

        let cfg = s.settings;
        match self.tab.get() {
            0 => {
                let Some(mid) = s.material() else {
                    return self.caption(
                        side,
                        State::new("Select a mesh to edit its material".to_owned()),
                    );
                };
                let mat = &s.model.materials[mid];
                let max_set = s
                    .model
                    .primitives
                    .iter()
                    .map(|p| p.colors.len())
                    .max()
                    .unwrap_or(0);
                if max_set > 0 {
                    self.button(
                        side,
                        format!("Vertex colors   COLOR_{}", s.color_set),
                        true,
                        move |p| {
                            p.edit(|s| s.color_set = (s.color_set + 1) % (max_set + 1));
                            p.inspect()
                        },
                    )?;
                }
                if !s.model.variants.is_empty() {
                    let label = s
                        .variant
                        .map_or("Default", |id| s.model.variants[id].as_str());
                    self.button(side, format!("Variant   {label}"), true, |p| {
                        p.edit(|s| {
                            s.variant = match s.variant {
                                None => Some(0),
                                Some(i) => (i + 1 < s.model.variants.len()).then_some(i + 1),
                            }
                        });
                        p.inspect()
                    })?;
                }
                self.caption(
                    side,
                    State::new(format!(
                        "{}   /   {}",
                        s.model.material_names[mid],
                        match s.material_users(mid) {
                            1 => "1 entity".to_owned(),
                            n => format!("Shared by {n} entities"),
                        }
                    )),
                )?;
                self.section("Surface")?;
                self.linear_picker(crate::interface::colors::Ink::Base(mid), mat.color)?;
                self.slider("Metallic", mat.metallic, [0., 1.], move |s, v| {
                    s.model.materials[mid].metallic = v
                })?;
                self.slider("Roughness", mat.roughness, [0., 1.], move |s, v| {
                    s.model.materials[mid].roughness = v
                })?;
            }
            1 => self.transform_fields(&s)?,
            3 => self.component_fields(&s)?,
            _ => {
                self.section("Viewport")?;
                self.button(side, format!("AA   {}", cfg.filter.label()), true, |p| {
                    p.edit(Studio::next_filter);
                    p.view_bars()?;
                    p.inspect()
                })?;
                self.slider("Resolution", cfg.scale, [0.5, 1.5], |s, v| {
                    s.settings.scale = v
                })?;
                self.section("Effects")?;
                let effects = cfg.effects;
                self.slider("GTAO radius", effects.gtao, [0., 2.], |s, x| {
                    s.settings.effects.gtao = x
                })?;
                self.slider("SSR", effects.reflections, [0., 1.], |s, x| {
                    s.settings.effects.reflections = x
                })?;
                self.slider("Bloom", effects.bloom, [0., 2.], |s, x| {
                    s.settings.effects.bloom = x
                })?;
                self.slider("Defocus (px)", effects.aperture, [0., 24.], |s, x| {
                    s.settings.effects.aperture = x
                })?;
                self.slider("Focus depth", effects.focus, [0.01, 20.], |s, x| {
                    s.settings.effects.focus = x
                })?;
                self.slider("Motion blur", effects.shutter, [0., 1.], |s, x| {
                    s.settings.effects.shutter = x
                })?;
                self.slider("Fog density", effects.fog, [0., 1.], |s, x| {
                    s.settings.effects.fog = x
                })?;
                self.section("Lighting")?;
                self.slider(
                    "Light direction",
                    cfg.direction,
                    [-std::f32::consts::PI, std::f32::consts::PI],
                    |s, v| s.settings.direction = v,
                )?;
                self.slider("Light intensity", cfg.intensity, [0., 12.], |s, v| {
                    s.settings.intensity = v
                })?;
                self.slider("Environment", cfg.environment, [0., 3.], |s, v| {
                    s.settings.environment = v
                })?;
                self.slider("Fill and rim", cfg.fill, [0., 8.], |s, v| {
                    s.settings.fill = v
                })?;
                if s.environment_map.is_some() {
                    self.button(side, "Reset HDR environment", false, |p| {
                        p.edit(|s| s.set_environment(None));
                        p.inspect()
                    })?;
                }
                self.slider("Exposure", cfg.exposure, [0.01, 3.], |s, v| {
                    s.settings.exposure = v
                })?;
                self.section("Geometry and shadows")?;
                self.slider("LOD error (px)", cfg.lod, [0., 20.], |s, v| {
                    s.settings.lod = v
                })?;
                self.button(
                    side,
                    if cfg.shadows {
                        if cfg.cascades {
                            "Shadows   4 cascades"
                        } else {
                            "Shadows   On"
                        }
                    } else {
                        "Shadows   Off"
                    },
                    cfg.shadows,
                    |p| {
                        p.edit(|s| {
                            let cfg = &mut s.settings;
                            (cfg.shadows, cfg.cascades) = match (cfg.shadows, cfg.cascades) {
                                (true, false) => (true, true),
                                (true, true) => (false, false),
                                _ => (true, false),
                            };
                        });
                        p.inspect()
                    },
                )?;
                self.slider("Contact radius", cfg.contact, [0., 0.25], |s, v| {
                    s.settings.contact = v
                })?;
                self.button(side, format!("View   {:?}", cfg.debug), true, |p| {
                    use DebugView::*;
                    p.navigate(|s| {
                        s.reset_history();
                        s.settings.debug = match s.settings.debug {
                            Lit => Albedo,
                            Albedo => Normals,
                            Normals => Roughness,
                            Roughness => Metallic,
                            Metallic => Depth,
                            Depth => Lit,
                        }
                    });
                    p.inspect()
                })?;
            }
        }
        Ok(())
    }
}
