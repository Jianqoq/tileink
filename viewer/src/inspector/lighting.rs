//! Keep view effects, shared scene lights and shadow budgets separately reachable
//! on narrow or undocked inspectors. Debug overlays are deliberately unsaved.
use super::*;
use tileink_runtime::studio::{Settings, Studio};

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

    pub(super) fn render_navigation(&self) -> Result<()> {
        self.action_row(|p, row| {
            for (i, label) in ["Output", "Lighting", "Shadows", "Water"]
                .into_iter()
                .enumerate()
            {
                p.button(row, label, p.render_page.get() == i, move |p| {
                    p.render_page.set(i);
                    p.scroll.scroll_to(0., 0.)?;
                    p.inspect()
                })?;
            }
            Ok(())
        })
    }

    pub(super) fn light_fields(&self, s: &Studio) -> Result<()> {
        let cfg = s.settings;
        let side = &self.inspector;
        self.group("Sun and sky")?;
        self.flag(
            if s.environment_map.is_some() {
                "HDR backdrop"
            } else {
                "Physical sky"
            }
            .into(),
            cfg.sky || cfg.ocean.enabled,
            |p, on| {
                // Reflection needs the sky. Undo must restore both switches together.
                p.edit(|s| {
                    s.settings.sky = on;
                    if !on {
                        s.settings.ocean.enabled = false;
                    }
                });
                p.inspect()
            },
        )?;
        self.slider(
            "Elevation °",
            cfg.elevation.to_degrees(),
            [-90., 90.],
            |s, v| s.settings.elevation = v.to_radians(),
        )?;
        if (cfg.sky || cfg.ocean.enabled) && s.environment_map.is_none() {
            self.slider("Haze", cfg.atmosphere.haze, [0., 8.], |s, v| {
                s.settings.atmosphere.haze = v
            })?;
        }
        self.slider(
            "Azimuth °",
            cfg.direction.to_degrees(),
            [-180., 180.],
            |s, v| s.settings.direction = v.to_radians(),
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

        self.button(
            side,
            "Ray tracing…",
            cfg.ray_shadows || cfg.ray_gi || cfg.ray_reflections,
            |p| {
                p.render_page.set(5);
                p.scroll.scroll_to(0., 0.)?;
                p.inspect()
            },
        )?;
        self.group("Indirect lighting")?;
        self.flag("Dynamic GI".into(), cfg.dynamic_gi, |p, on| {
            p.edit(|s| s.settings.dynamic_gi = on);
            p.inspect()
        })?;
        self.flag(
            "Isolate GI".into(),
            cfg.debug == DebugView::Irradiance,
            |p, on| {
                p.navigate(|s| {
                    s.reset_history();
                    s.settings.debug = if on {
                        DebugView::Irradiance
                    } else {
                        DebugView::Lit
                    };
                });
                p.inspect()
            },
        )?;
        let baked = s.baked().is_some();
        if cfg.dynamic_gi {
            self.caption(
                side,
                State::new("GPU probes   ·   3 × 3 × 3   ·   3 bounces".into()),
            )?;
        } else {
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
        }
        if baked || cfg.dynamic_gi {
            self.slider(
                if cfg.dynamic_gi {
                    "GI diffuse"
                } else {
                    "Baked diffuse"
                },
                cfg.baked_diffuse,
                [0., 1.],
                |s, v| s.settings.baked_diffuse = v,
            )?;
            self.slider("Probe specular", cfg.probe_reflections, [0., 1.], |s, v| {
                s.settings.probe_reflections = v
            })?;
        }

        Ok(())
    }

    pub(super) fn ocean_fields(&self, cfg: Settings) -> Result<()> {
        self.group("Spectral ocean")?;
        let sea = cfg.ocean;
        self.flag("Ocean surface".into(), sea.enabled, |p, on| {
            p.edit(|s| {
                s.settings.ocean.enabled = on;
                if on {
                    s.settings.sky = true;
                }
            });
            p.inspect()
        })?;
        if sea.enabled {
            self.flag(
                "Planar reflection".into(),
                cfg.planar_reflections,
                |p, on| {
                    p.edit(|s| s.settings.planar_reflections = on);
                    p.inspect()
                },
            )?;
            self.slider("Level (m)", sea.level, [-50., 50.], |s, v| {
                s.settings.ocean.level = v
            })?;
            self.slider("Wind (m/s)", sea.wind_speed, [0., 40.], |s, v| {
                s.settings.ocean.wind_speed = v
            })?;
            self.slider(
                "Wind angle °",
                sea.direction.to_degrees(),
                [-180., 180.],
                |s, v| s.settings.ocean.direction = v.to_radians(),
            )?;
            self.slider("Fetch (km)", sea.fetch * 0.001, [0.1, 1000.], |s, v| {
                s.settings.ocean.fetch = v * 1000.
            })?;
            self.slider("Choppiness", sea.choppiness, [0., 2.], |s, v| {
                s.settings.ocean.choppiness = v
            })?;
            self.slider("Time (s)", sea.time, [0., 120.], |s, v| {
                s.settings.ocean.time = v
            })?;
            self.group("Absorption per metre")?;
            for (i, label) in ["Red", "Green", "Blue"].into_iter().enumerate() {
                self.slider(label, sea.absorption[i], [0., 2.], move |s, v| {
                    s.settings.ocean.absorption[i] = v
                })?;
            }
        }
        Ok(())
    }
    pub(super) fn shadow_fields(&self, cfg: Settings) -> Result<()> {
        let side = &self.inspector;
        self.group("Directional shadows")?;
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

        if !cfg.shadows {
            return Ok(());
        }
        let q = cfg.shadow_quality;
        self.flag("Virtual shadow maps".into(), q.virtual_pages, |p, on| {
            p.edit(|s| {
                s.settings.shadow_quality.virtual_pages = on;
                s.reset_history();
            });
            p.inspect()
        })?;
        self.group("Resolution per tile")?;
        self.action_row(move |p, row| {
            for (side, label) in [(512, "512"), (1024, "1K"), (2048, "2K"), (4096, "4K")] {
                p.button(row, label, q.resolution == side, move |p| {
                    p.edit(|s| {
                        let q = &mut s.settings.shadow_quality;
                        q.resolution = side;
                        q.atlas_limit = (side * 2).max(2048);
                    });
                    p.inspect()
                })?;
            }
            Ok(())
        })?;
        self.caption(
            side,
            State::new(format!(
                "Atlas limit   {} × {} px",
                q.atlas_limit, q.atlas_limit
            )),
        )?;
        self.group("Filtering")?;
        self.slider(
            "Sun radius °",
            q.angular_radius.to_degrees(),
            [0., 8.],
            |s, v| s.settings.shadow_quality.angular_radius = v.to_radians(),
        )?;
        self.slider("Contact ray", q.contact_length, [0., 2.], |s, v| {
            s.settings.shadow_quality.contact_length = v
        })?;
        if cfg.cascades {
            self.slider("Blend %", q.transition * 100., [0., 40.], |s, v| {
                s.settings.shadow_quality.transition = v * 0.01
            })?;
            self.flag("Show cascades".into(), q.show_splits, |p, on| {
                p.navigate(|s| {
                    s.settings.shadow_quality.show_splits = on;
                    s.reset_history()
                });
                p.inspect()
            })?;
        }
        Ok(())
    }
}
