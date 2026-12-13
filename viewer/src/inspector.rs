use crate::panel::Panel;
use anyhow::Result;
use gfx_ui::var::State;

use tileink::scene3d::DebugView;
use tileink_runtime::studio::Studio;

impl Panel {
    fn bake(&self) -> Result<()> {
        let Some(tx) = self.sender.get().cloned() else {
            return Ok(());
        };
        if self.baking.get() {
            return Ok(());
        }
        let job = self.studio.borrow_mut().prepare_bake();
        std::thread::Builder::new()
            .name("irradiance".into())
            .spawn(move || {
                let result = job.integrate(4).map_err(|e| e.to_string());
                let _ = tx.send(crate::panel::Message::Baked(result));
            })?;
        self.baking.set(true);
        self.inspect()
    }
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
                self.shader_controls(mid, mat.shader.as_deref())?;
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
                let game = self.game_effects.get();
                self.action_row(move |p, row| {
                    for (label, dst) in [("Scene effects", false), ("Game effects", true)] {
                        p.button(row, label, game == dst, move |p| {
                            p.game_effects.set(dst);
                            p.inspect()
                        })?;
                    }
                    Ok(())
                })?;
                use tileink::scene3d::pbr::Effects;
                let effects = if game {
                    s.game_view.effects
                } else {
                    cfg.effects
                };
                let field = |name, range, f: fn(&mut Effects) -> &mut f32| {
                    let mut e = effects;
                    self.slider(name, *f(&mut e), range, move |s, x| {
                        *f(if game {
                            &mut s.game_view.effects
                        } else {
                            &mut s.settings.effects
                        }) = x;
                    })
                };
                field("GTAO radius", [0., 2.], |e| &mut e.gtao)?;
                field("SSR", [0., 1.], |e| &mut e.reflections)?;
                field("Bloom", [0., 2.], |e| &mut e.bloom)?;
                field("Defocus (px)", [0., 24.], |e| &mut e.aperture)?;
                field("Focus depth", [0.01, 20.], |e| &mut e.focus)?;
                field("Motion blur", [0., 1.], |e| &mut e.shutter)?;
                field("Fog density", [0., 1.], |e| &mut e.fog)?;
                self.group("Lighting")?;
                self.flag(
                    "Local shadows".into(),
                    cfg.shadows && cfg.local_shadows,
                    |p, enabled| {
                        p.edit(|s| {
                            s.settings.local_shadows = enabled;
                            if enabled {
                                s.settings.shadows = true;
                            }
                        });
                        p.inspect()
                    },
                )?;
                let baked = s.baked().is_some();
                self.action_row(move |p, line| {
                    p.button(
                        line,
                        if p.baking.get() {
                            "Baking…"
                        } else if baked {
                            "Rebake lighting"
                        } else {
                            "Bake lighting"
                        },
                        true,
                        Self::bake,
                    )?;
                    if baked {
                        p.button(line, "Clear bake", false, |p| {
                            p.studio.borrow_mut().clear_bake();
                            p.update_title();
                            p.navigate(|_| {});
                            p.inspect()
                        })?;
                    }
                    Ok(())
                })?;
                if baked {
                    self.slider("Baked diffuse", cfg.baked_diffuse, [0., 1.], |s, v| {
                        s.settings.baked_diffuse = v
                    })?;
                    self.slider("Probe specular", cfg.probe_reflections, [0., 1.], |s, v| {
                        s.settings.probe_reflections = v
                    })?;
                }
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
                            cfg.local_shadows &= cfg.shadows;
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
