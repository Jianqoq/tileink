//! Keep view effects, shared scene lights and shadow budgets separately reachable
//! on narrow or undocked inspectors. Debug overlays are deliberately unsaved.
use super::*;
use tileink_runtime::studio::{Settings, Studio};

impl Panel {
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
        self.group("Ray shadows")?;
        if cfg.lighting == tileink_runtime::studio::LightingMode::Hybrid {
            self.flag("Ray shadows".into(), cfg.ray_shadows, |p, on| {
                p.edit(|s| s.settings.ray_shadows = on);
                p.inspect()
            })?;
            self.slider(
                "Sun radius °",
                cfg.sun_radius.to_degrees(),
                [0., 8.],
                |s, v| s.settings.sun_radius = v.to_radians(),
            )?;
        } else {
            self.caption(
                &self.inspector,
                State::new("Visibility along camera paths".to_string()),
            )?;
        }
        Ok(())
    }
}
