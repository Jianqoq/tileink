//! Ray controls are scoped to the selected camera. A denoiser processes
//! native pixels here, so the raster sampling page is hidden while tracing.
use super::*;
use tileink_runtime::studio::{Studio, rays::*};

fn options(s: &mut Studio, game: bool) -> &mut Options {
    if game {
        &mut s.game_view.sampling.rays
    } else {
        &mut s.settings.sampling.rays
    }
}
impl Panel {
    fn ray_choices<T: Copy + PartialEq + 'static>(
        &self,
        game: bool,
        current: T,
        items: &[(&'static str, T)],
        apply: fn(&mut Options, T),
    ) -> Result<()> {
        let items = items.to_vec();
        self.action_row(move |p, row| {
            for &(name, v) in &items {
                p.button(row, name, current == v, move |p| {
                    p.edit(|s| apply(options(s, game), v));
                    p.inspect()
                })?;
            }
            Ok(())
        })
    }
    pub(super) fn ray_controls(&self, s: &Studio) -> Result<()> {
        self.section("Ray tracing")?;
        let game = self.game_effects.get();
        self.action_row(move |p, row| {
            for (label, g) in [("Scene camera", false), ("Game camera", true)] {
                p.button(row, label, g == game, move |p| {
                    p.game_effects.set(g);
                    p.inspect()
                })?;
            }
            Ok(())
        })?;
        let r = if game {
            s.game_view.sampling.rays
        } else {
            s.settings.sampling.rays
        };
        self.group("Transport")?;
        self.ray_choices(
            game,
            r.mode,
            &[
                ("Off", Mode::Off),
                ("Hybrid", Mode::Hybrid),
                ("Path", Mode::Path),
            ],
            |q, m| q.mode = m,
        )?;
        if r.mode == Mode::Off {
            return Ok(());
        }
        self.group("Ray geometry")?;
        self.ray_choices(
            game,
            r.geometry,
            &[
                ("Tileink", GeometryMode::Tileink),
                ("RTX Mega Geometry", GeometryMode::RtxMegaGeometry),
            ],
            |q, mode| q.geometry = mode,
        )?;
        self.group("Top level")?;
        self.ray_choices(
            game,
            r.top_level,
            &[
                ("TLAS", TopLevel::Standard),
                ("PTLAS", TopLevel::Partitioned),
            ],
            |q, mode| q.top_level = mode,
        )?;
        self.group("Geometry detail")?;
        self.ray_choices(
            game,
            r.continuous_lod,
            &[("Original (no LOD)", false), ("Continuous LOD", true)],
            |q, enabled| q.continuous_lod = enabled,
        )?;
        if r.continuous_lod {
            self.slider(
                "LOD error (px)",
                r.lod_error_pixels,
                [0., 4.],
                move |s, v| {
                    options(s, game).lod_error_pixels = v;
                },
            )?;
            self.slider(
                "Idle LOD cache (MiB)",
                r.lod_cache_mib as f32,
                [0., 1024.],
                move |s, v| {
                    options(s, game).lod_cache_mib = v.round() as u32;
                },
            )?;
        }
        self.group(if r.local_paths && r.bounces < 2 {
            "Path schedule (Megakernel below 2 bounces)"
        } else {
            "Path schedule"
        })?;
        self.ray_choices(
            game,
            (r.local_paths, r.wavefront),
            &[
                ("Megakernel", (false, false)),
                ("Local", (true, false)),
                ("Wavefront", (false, true)),
            ],
            |q, choice| (q.local_paths, q.wavefront) = choice,
        )?;
        if r.mode == Mode::Hybrid {
            let available = r.settings().is_some_and(|v| v.supports_deferred_direct());
            self.group(if available {
                "Direct lighting"
            } else {
                "Direct lighting  ·  Integrated fallback"
            })?;
            self.ray_choices(
                game,
                r.deferred_direct,
                &[("Integrated", false), ("Deferred", true)],
                |q, v| q.deferred_direct = v,
            )?;
            if available && r.deferred_direct {
                if r.bounces >= 2 {
                    self.group("Indirect paths")?;
                    self.ray_choices(
                        game,
                        r.path_roulette,
                        &[("Full depth", false), ("Russian roulette", true)],
                        |q, v| q.path_roulette = v,
                    )?;
                }
                self.group("Spatial denoising  ·  strength")?;
                for (i, label) in ["GI filter", "Reflection filter", "Refraction filter"]
                    .into_iter()
                    .enumerate()
                {
                    self.slider(label, r.indirect_denoise[i], [0., 1.], move |s, v| {
                        options(s, game).indirect_denoise[i] = v;
                    })?;
                }
            }
        }
        let (nrd, rr) = s.ray_filters();
        let mut filters = vec![("Raw", Denoise::Off)];
        if nrd {
            filters.extend([("REBLUR", Denoise::Reblur), ("RELAX", Denoise::Relax)])
        }
        if rr {
            filters.push(("RR", Denoise::RR))
        }
        self.group("Denoising  ·  Native")?;
        self.ray_choices(game, r.denoise, &filters, |q, f| q.denoise = f)?;
        if r.denoise == Denoise::RR {
            self.ray_choices(
                game,
                r.model,
                &[
                    ("Auto", Model::Default),
                    ("D", Model::D),
                    ("E", Model::E),
                    ("F", Model::F),
                ],
                |q, v| q.model = v,
            )?;
        }
        self.group("Sampling")?;
        self.ray_choices(
            game,
            r.sampling,
            &[
                ("Random", Pattern::Independent),
                ("Stratified", Pattern::Stratified),
                ("Adaptive", Pattern::Adaptive),
            ],
            |q, v| q.sampling = v,
        )?;
        self.slider("Samples", r.samples as f32, [1., 64.], move |s, v| {
            options(s, game).samples = v.round() as u32
        })?;
        if r.sampling == Pattern::Adaptive {
            self.group("Target error  ·  3+ SPP")?;
            self.ray_choices(
                game,
                r.adaptive_target_error,
                &[
                    ("Full", 0.),
                    ("0.005", 0.005),
                    ("0.01", 0.01),
                    ("0.02", 0.02),
                ],
                |q, v| q.adaptive_target_error = v,
            )?;
        }
        let depth = match r.reuse {
            Reuse::Path => [1., 7.],
            Reuse::Enhanced => [0., 7.],
            Reuse::Indirect => [1., 32.],
            _ => [0., 32.],
        };
        self.slider("Bounces", r.bounces as f32, depth, move |s, v| {
            options(s, game).bounces = v.round() as u32
        })?;
        self.group("ReSTIR")?;
        self.ray_choices(
            game,
            r.reuse,
            &[
                ("Off", Reuse::Off),
                ("DI", Reuse::Direct),
                ("GI", Reuse::Indirect),
                ("PT", Reuse::Path),
                ("Enhanced", Reuse::Enhanced),
            ],
            |q, v| {
                q.reuse = v;
                if v != Reuse::Off {
                    q.cache = Cache::Native
                }
                if matches!(v, Reuse::Indirect | Reuse::Path) {
                    q.bounces = q.bounces.max(1)
                }
                if matches!(v, Reuse::Path | Reuse::Enhanced) {
                    q.bounces = q.bounces.min(7)
                }
            },
        )?;
        self.group("Indirect cache")?;
        self.ray_choices(
            game,
            r.cache,
            &[
                ("Native", Cache::Native),
                ("SHaRC", Cache::Sharc),
                ("NRC", Cache::Nrc),
            ],
            |q, v| {
                q.cache = v;
                if v != Cache::Native {
                    q.reuse = Reuse::Off
                }
            },
        )?;
        if r.cache == Cache::Nrc {
            self.slider("Half extent", r.extent, [0.1, 200.], move |s, v| {
                options(s, game).extent = v
            })?;
        }
        self.ray_choices(
            game,
            r.caustics,
            &[("Standard", false), ("Caustic split", true)],
            |q, v| q.caustics = v,
        )?;
        self.group("Lighting")?;
        self.slider("Key light", r.key, [0., 20.], move |s, v| {
            options(s, game).key = v
        })?;
        self.slider("Exposure", r.exposure, [-8., 8.], move |s, v| {
            options(s, game).exposure = v
        })?;
        for (i, name) in ["Sky red", "Sky green", "Sky blue"].into_iter().enumerate() {
            self.slider(name, r.environment[i], [0., 4.], move |s, v| {
                options(s, game).environment[i] = v
            })?;
        }
        Ok(())
    }
}
