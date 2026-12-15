use super::*;
use tileink_runtime::studio::Settings;

impl Panel {
    pub(super) fn render_navigation(&self) -> Result<()> {
        self.action_row(|p, row| {
            for (i, label) in ["Output", "Sky", "Water"].into_iter().enumerate() {
                p.button(row, label, p.render_page.get() == i, move |p| {
                    p.render_page.set(i);
                    p.scroll.scroll_to(0., 0.)?;
                    p.inspect()
                })?;
            }
            Ok(())
        })
    }
    pub(super) fn sky_fields(&self, cfg: Settings) -> Result<()> {
        self.group("Sky background")?;
        self.flag("Procedural sky".into(), cfg.sky, |p, on| {
            p.edit(|s| s.settings.sky = on);
            p.inspect()
        })?;
        if cfg.sky || cfg.ocean.enabled {
            self.slider("Haze", cfg.atmosphere.haze, [0., 8.], |s, v| {
                s.settings.atmosphere.haze = v
            })?;
            self.slider("Sky brightness", cfg.sky_brightness, [0., 12.], |s, v| {
                s.settings.sky_brightness = v
            })?;
            self.slider(
                "Azimuth",
                cfg.direction.to_degrees(),
                [-180., 180.],
                |s, v| s.settings.direction = v.to_radians(),
            )?;
            self.slider(
                "Elevation",
                cfg.elevation.to_degrees(),
                [-90., 90.],
                |s, v| s.settings.elevation = v.to_radians(),
            )?;
        }
        Ok(())
    }
    pub(super) fn ocean_fields(&self, cfg: Settings) -> Result<()> {
        self.group("Spectral ocean")?;
        let sea = cfg.ocean;
        self.flag("Ocean surface".into(), sea.enabled, |p, on| {
            p.edit(|s| s.settings.ocean.enabled = on);
            p.inspect()
        })?;
        if sea.enabled {
            self.flag(
                "Wave trains (experimental)".into(),
                sea.wave_trains,
                |p, on| {
                    p.edit(|s| s.settings.ocean.wave_trains = on);
                    p.inspect()
                },
            )?;
            self.flag("Contact spray".into(), sea.spray, |p, on| {
                p.edit(|s| s.settings.ocean.spray = on);
                p.inspect()
            })?;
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
}
