//! The camera selector controls both reconstruction and post effects.
//! Presets resolve per device. Manual choices stay serialized verbatim.
use super::*;
use tileink_runtime::studio::{Filter, Settings, Studio};
impl Panel {
    fn set_filter(&self, game: bool, f: Filter) -> Result<()> {
        self.edit(|s| {
            if game {
                s.game_view.filter = f
            } else {
                s.settings.filter = f
            }
        });
        self.view_bars()?;
        self.inspect()
    }
    pub(super) fn sampling_fields(&self, cfg: Settings, game: bool) -> Result<()> {
        self.action_row(move |p, row| {
            p.button(
                row,
                format!("AA   {}", cfg.filter.label()),
                true,
                move |p| {
                    let next = p.studio.borrow().successor(cfg.filter);
                    p.set_filter(game, next)
                },
            )?;
            p.button(row, "Sampling…", false, |p| {
                p.render_page.set(4);
                p.scroll.scroll_to(0., 0.)?;
                p.inspect()
            })
        })?;
        self.slider("Resolution", cfg.scale, [0.5, 1.5], move |s, v| {
            if game {
                s.game_view.scale = v
            } else {
                s.settings.scale = v
            }
        })
    }
    pub(super) fn sampling_details(&self, s: &Studio) -> Result<()> {
        let game = self.game_effects.get();
        self.section("Anti-aliasing")?;
        self.action_row(move |p, row| {
            for (label, view) in [("Scene camera", false), ("Game camera", true)] {
                p.button(row, label, game == view, move |p| {
                    p.game_effects.set(view);
                    p.inspect()
                })?;
            }
            Ok(())
        })?;
        let cfg = if game { s.game_settings() } else { s.settings };
        let manual = Filter::ALL.contains(&cfg.filter);
        self.group("Preset")?;
        self.action_row(move |p, row| {
            for (label, filter) in [
                ("Auto", Filter::Auto),
                ("Performance", Filter::Performance),
                ("Quality", Filter::Quality),
                ("Custom", Filter::Off),
            ] {
                let active = if filter == Filter::Off {
                    manual
                } else {
                    filter == cfg.filter
                };
                p.button(row, label, active, move |p| {
                    if active {
                        Ok(())
                    } else {
                        p.set_filter(game, filter)
                    }
                })?;
            }
            Ok(())
        })?;
        match cfg.filter {
            Filter::Auto => {
                self.caption(
                    &self.inspector,
                    State::new("Native AA at rest  ·  Off under sustained load".into()),
                )?;
                self.slider(
                    "Target fps",
                    cfg.sampling.target_fps as f32,
                    [15., 240.],
                    move |s, v| {
                        let q = if game {
                            &mut s.game_view.sampling
                        } else {
                            &mut s.settings.sampling
                        };
                        q.target_fps = v.round() as u32;
                    },
                )?;
            }
            Filter::Performance => self.caption(
                &self.inspector,
                State::new("Full resolution  ·  AA off".into()),
            )?,
            Filter::Quality => self.caption(
                &self.inspector,
                State::new("FSR Native AA  ·  DLAA or MSAA fallback".into()),
            )?,
            _ => {
                self.group("Reconstruction")?;
                let support = s.reconstruction_support().unwrap_or_default();
                for row in [
                    &[Filter::Off, Filter::Fsr, Filter::Dlaa][..],
                    &[Filter::Msaa2, Filter::Msaa4, Filter::Msaa8],
                    &[Filter::Ssaa2, Filter::Ssaa4],
                ] {
                    self.action_row(move |p, line| {
                        for &filter in row {
                            if !filter.available(support) {
                                continue;
                            }
                            let label = filter.label();
                            p.button(line, label, cfg.filter == filter, move |p| {
                                p.set_filter(game, filter)
                            })?;
                        }
                        Ok(())
                    })?;
                }
            }
        }
        use tileink::scene3d::SuperResolution as Sr;
        let support = s.reconstruction_support().unwrap_or_default();
        let rr =
            cfg.active_denoiser(support) == tileink_runtime::bevy_tileink::Denoiser::Reconstruction;
        for (name, modes) in [
            ("FSR", [Sr::FsrQuality, Sr::FsrBalanced, Sr::FsrPerformance]),
            ("DLSS", [Sr::Quality, Sr::Balanced, Sr::Performance]),
        ] {
            if !support.supports(modes[0], rr) {
                continue;
            }
            self.group(name)?;
            self.action_row(move |p, row| {
                for (label, mode) in ["Off", "Quality", "Balanced", "Perf."].into_iter().zip([
                    Sr::Off,
                    modes[0],
                    modes[1],
                    modes[2],
                ]) {
                    p.button(row, label, cfg.upscale == mode, move |p| {
                        p.edit(|s| {
                            if game {
                                s.game_view.upscale = mode
                            } else {
                                s.settings.upscale = mode
                            }
                        });
                        p.inspect()
                    })?;
                }
                Ok(())
            })?;
        }
        if rr || cfg.upscale != Sr::Off {
            self.caption(
                &self.inspector,
                State::new("Reconstruction overrides native AA".into()),
            )?;
        }
        self.group("Detail filtering")?;
        self.flag("Specular AA".into(), cfg.sampling.specular, move |p, on| {
            p.edit(|s| {
                if game {
                    s.game_view.sampling.specular = on
                } else {
                    s.settings.sampling.specular = on
                }
            });
            p.inspect()
        })?;
        self.slider(
            "Curve min px",
            cfg.sampling.curve_width,
            [0., 2.],
            move |s, v| {
                let q = if game {
                    &mut s.game_view.sampling
                } else {
                    &mut s.settings.sampling
                };
                q.curve_width = v;
            },
        )?;
        self.caption(
            &self.inspector,
            State::new("Minimum screen width for curves.".into()),
        )?;
        Ok(())
    }
}
