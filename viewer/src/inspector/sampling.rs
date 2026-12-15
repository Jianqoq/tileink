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
                ("Custom", Filter::Taa),
            ] {
                let active = if filter == Filter::Taa {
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
                    State::new("TAA at rest  ·  FXAA under sustained load".into()),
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
                State::new("FXAA  ·  Single-frame edge smoothing".into()),
            )?,
            Filter::Quality => self.caption(
                &self.inspector,
                State::new("TAA + 4× MSAA  ·  TAA on unsupported GPUs".into()),
            )?,
            _ => {
                self.group("Reconstruction")?;
                for row in [
                    &[Filter::Off, Filter::Fxaa, Filter::Smaa, Filter::Taa][..],
                    &[Filter::Msaa2, Filter::Msaa4, Filter::Msaa8],
                    &[Filter::Ssaa2, Filter::Ssaa4, Filter::Tsr, Filter::Tsr2],
                    &[Filter::Hybrid, Filter::TaaSsaa2],
                ] {
                    self.action_row(move |p, line| {
                        for &filter in row {
                            let label = if filter == Filter::Smaa {
                                "SMAA"
                            } else {
                                filter.label()
                            };
                            p.button(line, label, cfg.filter == filter, move |p| {
                                p.set_filter(game, filter)
                            })?;
                        }
                        Ok(())
                    })?;
                }
            }
        }
        self.group("Detail filtering")?;
        for (label, value, thin) in [
            ("Thin geometry", cfg.sampling.thin_geometry, true),
            ("Specular AA", cfg.sampling.specular, false),
        ] {
            self.flag(label.into(), value, move |p, on| {
                p.edit(|s| {
                    let q = if game {
                        &mut s.game_view.sampling
                    } else {
                        &mut s.settings.sampling
                    };
                    if thin {
                        q.thin_geometry = on
                    } else {
                        q.specular = on
                    }
                });
                p.inspect()
            })?;
        }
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
            State::new("Thin geometry uses TAA. Width applies to curves.".into()),
        )?;
        Ok(())
    }
}
