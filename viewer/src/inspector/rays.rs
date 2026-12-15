//! Separate the per-frame lighting switches from offline export settings.
//! A worker takes a camera and model snapshot, never a live GPU allocation.
use super::*;
use tileink_runtime::studio::Studio;
impl Panel {
    pub(super) fn ray_fields(&self, s: &Studio) -> Result<()> {
        let cfg = s.settings;
        let side = &self.inspector;
        use tileink_runtime::studio::LightingMode;
        self.group("Real-time lighting")?;
        self.action_row(move |p, row| {
            for (label, mode) in [
                ("Hybrid RT", LightingMode::Hybrid),
                ("Path tracing", LightingMode::Path),
            ] {
                p.button(row, label, cfg.lighting == mode, move |p| {
                    p.edit(|s| s.settings.lighting = mode);
                    p.inspect()
                })?;
            }
            Ok(())
        })?;
        if cfg.lighting == LightingMode::Hybrid {
            for (index, label, value) in [
                (0, "Ray shadows", cfg.ray_shadows),
                (1, "Ray reflections", cfg.ray_reflections),
                (2, "Ray GI", cfg.ray_gi),
            ] {
                self.flag(label.into(), value, move |p, on| {
                    p.edit(|s| match index {
                        0 => s.settings.ray_shadows = on,
                        1 => s.settings.ray_reflections = on,
                        _ => s.settings.ray_gi = on,
                    });
                    p.inspect()
                })?;
            }
        } else {
            self.caption(
                side,
                State::new("3 surface hits · 1 sample per frame".to_string()),
            )?;
        }
        use tileink_runtime::bevy_tileink::{Denoiser, RayPreset};
        if let Some(support) = s.reconstruction_support() {
            let enabled = cfg.lighting == LightingMode::Path
                || cfg.ray_shadows
                || cfg.ray_gi
                || cfg.ray_reflections;
            let active = cfg.active_denoiser(support);
            if enabled && (support.nrd || support.dlss_rr) {
                self.group("Denoiser")?;
                self.action_row(move |p, row| {
                    for mode in Denoiser::choices(support) {
                        p.button(row, mode.label(), active == mode, move |p| {
                            p.edit(|s| s.settings.denoiser = mode);
                            p.inspect()
                        })?;
                    }
                    Ok(())
                })?;
                if active == Denoiser::Reconstruction {
                    self.caption(side, State::new("Model preference".into()))?;
                    self.action_row(move |p, row| {
                        for model in [RayPreset::Auto, RayPreset::D, RayPreset::E, RayPreset::F] {
                            p.button(row, format!("{model:?}"), cfg.rr_model == model, move |p| {
                                p.edit(|s| s.settings.rr_model = model);
                                p.inspect()
                            })?;
                        }
                        Ok(())
                    })?;
                }
            }
            let traversal = if s.supports_ray_queries() == Some(true) {
                "Hardware queries"
            } else {
                "GPU compute"
            };
            let filter = if !enabled {
                "Rays off"
            } else if active == Denoiser::Off {
                "Raw rays"
            } else {
                active.label()
            };
            self.caption(side, State::new(format!("{traversal}   ·   {filter}")))?;
        }
        self.group("Export still image")?;
        self.caption(
            side,
            State::new(format!("Scene camera   ·   {} × {}", s.size[0], s.size[1])),
        )?;
        for (label, options, cell) in [
            (
                "Samples per pixel",
                [8, 32, 64, 128],
                self.path_samples.clone(),
            ),
            (
                "Max. surface hits",
                [2, 4, 6, 12],
                self.path_bounces.clone(),
            ),
        ] {
            self.caption(side, State::new(label.into()))?;
            self.action_row(move |p, row| {
                for value in options {
                    let state = cell.clone();
                    p.button(row, value.to_string(), state.get() == value, move |p| {
                        state.set(value);
                        p.inspect()
                    })?;
                }
                Ok(())
            })?;
        }
        let sky = if s.environment_map.is_some() {
            "HDR panorama"
        } else if cfg.sky || cfg.ocean.enabled {
            "Atmosphere"
        } else {
            "Uniform sky"
        };
        let surface = if cfg.ocean.enabled {
            "   ·   Ocean"
        } else {
            ""
        };
        self.caption(
            side,
            State::new(format!("Current pose   ·   {sky}{surface}")),
        )?;
        self.button(
            side,
            if self.tracing.get() {
                "Rendering…"
            } else {
                "Export image…"
            },
            true,
            Self::export_paths,
        )?;
        self.caption(side, State::new("PNG display color or linear EXR".into()))
    }
    fn export_paths(&self) -> Result<()> {
        if self.tracing.get() {
            return Ok(());
        }
        let Some(sender) = self.sender.get().cloned() else {
            return Ok(());
        };
        let Some(mut path) = rfd::FileDialog::new()
            .set_title("Path tracing")
            .set_file_name("render.png")
            .add_filter("PNG / OpenEXR", &["png", "exr"])
            .save_file()
        else {
            return Ok(());
        };
        if path.extension().is_none() {
            path.set_extension("png");
        }
        let mut s = self.studio.borrow_mut();
        let size = s.size;
        let exposure = s.settings.exposure;
        let job = s.prepare_export();
        drop(s);
        let samples = self.path_samples.get();
        let bounces = self.path_bounces.get();
        std::thread::Builder::new()
            .name("camera-paths".into())
            .spawn(move || {
                let result = job
                    .trace(size, samples, bounces)
                    .and_then(|image| crate::offline::save(&path, size, &image, exposure))
                    .map(|()| path)
                    .map_err(|e| e.to_string());
                let _ = sender.send(crate::panel::Message::Traced(result));
            })?;
        self.tracing.set(true);
        self.inspect()
    }
}
