//! Separate the per-frame lighting switches from offline export settings.
//! A worker takes a camera and model snapshot, never a live GPU allocation.
use super::*;
use tileink_runtime::studio::Studio;
impl Panel {
    pub(super) fn ray_fields(&self, s: &Studio) -> Result<()> {
        let cfg = s.settings;
        let side = &self.inspector;
        self.group("Ray tracing")?;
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

        use tileink_runtime::studio::RayPreset;
        if let Some(support) = s.reconstruction_support() {
            use tileink::scene3d::SuperResolution as Sr;
            if support.dlss_sr {
                self.caption(side, State::new("DLSS Super Resolution".into()))?;
                self.action_row(move |p, row| {
                    for (label, mode) in [
                        ("Off", Sr::Off),
                        ("Quality", Sr::Quality),
                        ("Balanced", Sr::Balanced),
                        ("Perf.", Sr::Performance),
                    ] {
                        p.button(row, label, cfg.dlss_sr == mode, move |p| {
                            p.edit(|s| s.settings.dlss_sr = mode);
                            p.inspect()
                        })?;
                    }
                    Ok(())
                })?;
            }
            if support.dlss_rr {
                self.flag("DLSS Ray Reconstruction".into(), cfg.dlss_rr, |p, on| {
                    p.edit(|s| s.settings.dlss_rr = on);
                    p.inspect()
                })?;
                if cfg.dlss_rr {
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
            let filter = if !cfg.ray_gi && !cfg.ray_shadows && !cfg.ray_reflections {
                "Rays off"
            } else if cfg.dlss_rr && support.dlss_rr {
                if support.dlss_sr && cfg.dlss_sr != Sr::Off {
                    "DLSS RR + SR"
                } else {
                    "DLSS RR · Native"
                }
            } else if support.nrd {
                "NRD"
            } else {
                "Raw rays"
            };
            self.caption(side, State::new(format!("{traversal}   ·   {filter}")))?;
        }
        self.group("Path tracing")?;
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
        let job = s.prepare_bake();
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
