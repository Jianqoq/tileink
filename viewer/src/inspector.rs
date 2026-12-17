use crate::panel::Panel;
use anyhow::Result;
use gfx_ui::var::State;

use tileink::scene3d::DebugView;

mod gpu_views;
mod rays;
mod sampling;
mod scenery;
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
        self.hosted().draw_inspector_here()
    }
    fn draw_inspector_here(&self) -> Result<()> {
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
                if let Err(e) = s.prewarm_graph() {
                    self.status.set(format!("Material warmup · {e}"));
                }
                self.shader_controls(mid, mat.shader.as_deref())?;
            }
            1 => self.transform_fields(&s)?,
            3 => self.component_fields(&s)?,
            _ => {
                self.render_navigation()?;
                match self.render_page.get() {
                    1 => return self.sky_fields(cfg),
                    2 => return self.ocean_fields(cfg),
                    3 => return self.sampling_details(&s),
                    4 => return self.gpu_views(cfg.debug),
                    5 => return self.ray_controls(&s),
                    _ => {}
                }
                self.button(
                    side,
                    "GPU diagnostics…",
                    cfg.debug != DebugView::Color,
                    |p| {
                        p.render_page.set(4);
                        p.scroll.scroll_to(0., 0.)?;
                        p.inspect()
                    },
                )?;
                self.section("Viewport")?;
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
                let view = if game { s.game_settings() } else { cfg };
                let active = view.sampling.rays.settings().is_some();
                self.button(side, "Ray tracing…", active, |p| {
                    p.render_page.set(5);
                    p.scroll.scroll_to(0., 0.)?;
                    p.inspect()
                })?;
                if active {
                    return Ok(());
                }
                self.sampling_fields(view, game)?;
                self.section("Post effects")?;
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
                field("Bloom", [0., 2.], |e| &mut e.bloom)?;
                field("Defocus (px)", [0., 24.], |e| &mut e.aperture)?;
                field("Focus depth", [0.01, 20.], |e| &mut e.focus)?;
                field("Motion blur", [0., 1.], |e| &mut e.shutter)?;
                field("Fog density", [0., 1.], |e| &mut e.fog)?;
                self.group("Fog quality")?;
                self.action_row(move |p, row| {
                    use tileink::scene3d::pbr::FogQuality;
                    for (quality, label) in FogQuality::ALL
                        .into_iter()
                        .zip(["Low", "Medium", "High", "Ultra"])
                    {
                        p.named_button(
                            row,
                            format!("Fog quality {label}"),
                            label.into(),
                            effects.fog_quality == quality,
                            move |p| {
                                p.edit(|s| {
                                    let e = if game {
                                        &mut s.game_view.effects
                                    } else {
                                        &mut s.settings.effects
                                    };
                                    e.fog_quality = quality;
                                });
                                p.inspect()
                            },
                        )?;
                    }
                    Ok(())
                })?;
                self.section("Geometry")?;
                self.slider("LOD error (px)", cfg.lod, [0., 20.], |s, v| {
                    s.settings.lod = v
                })?;
            }
        }
        Ok(())
    }
}
