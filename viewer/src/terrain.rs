//! Brush samples are local to the selected instance. Commit a complete
//! stroke as a single undo step, keeping intermediate drag frames lightweight.
use crate::Panel;
use anyhow::{Result, ensure};
use glam::Vec2;
use std::cell::{Cell, RefCell};
use tileink_runtime::{
    studio::Studio,
    terrain::{Brush, Terrain},
};

pub struct Tools {
    pub brush: Cell<Option<Brush>>,
    pub radius: Cell<f32>,
    strength: Cell<f32>,
    pub stroke: RefCell<Vec<Vec2>>,
}
impl Default for Tools {
    fn default() -> Self {
        Self {
            brush: Cell::new(None),
            radius: Cell::new(3.),
            strength: Cell::new(0.8),
            stroke: Default::default(),
        }
    }
}
impl Panel {
    pub fn make_terrain(&self) -> Result<()> {
        let mut s = self.studio.borrow_mut();
        let t = Terrain::new(64, 32, s.scene.len() as u32 + 1)?;
        let result = s.add_terrain(t);
        drop(s);
        if let Err(err) = result {
            self.status.set(err.to_string());
            return Ok(());
        }
        self.tab.set(1);
        self.rebuild()
    }
    pub fn terrain_fields(&self, s: &Studio) -> Result<()> {
        let Some(t) = s.terrain(s.selected) else {
            return Ok(());
        };
        self.group("Terrain")?;
        self.caption(
            &self.inspector,
            gfx_ui::var::State::new(format!(
                "{} × {} samples    /    {} m    /    {} patches",
                t.side(),
                t.side(),
                t.span(),
                ((t.side() - 1) / 16).pow(2)
            )),
        )?;
        use Brush::*;
        for actions in [
            [("Raise", Raise), ("Lower", Lower), ("Smooth", Smooth)],
            [("Meadow", Meadow), ("Sand", Sand), ("Stone", Stone)],
            [
                ("Scatter trees", Forest),
                ("Erase trees", Clear),
                ("Finish", Clear),
            ],
        ] {
            self.action_row(move |p, row| {
                for (title, brush) in actions {
                    let tool = (title != "Finish").then_some(brush);
                    p.button(
                        row,
                        title,
                        p.land.brush.get() == tool && tool.is_some(),
                        move |p| {
                            p.land.brush.set(tool);
                            p.land.stroke.borrow_mut().clear();
                            p.publish();
                            p.inspect()
                        },
                    )?;
                }
                Ok(())
            })?;
        }
        for (name, cell, limit) in [
            ("Radius (m)", self.land.radius.get(), 128.),
            ("Strength", self.land.strength.get(), 1.),
        ] {
            self.field(name.into(), cell.to_string(), move |p, text| {
                let v = text.trim().parse::<f32>()?;
                ensure!(
                    v.is_finite() && v > 0. && v <= limit,
                    "expected a number in (0, {limit}]"
                );
                if name == "Strength" {
                    p.land.strength.set(v)
                } else {
                    p.land.radius.set(v)
                }
                Ok(())
            })?;
        }
        self.button(&self.inspector, "Bake navigation", false, Self::bake_route)?;
        self.button(&self.inspector, "Load heightmap…", false, |p| {
            let Some(file) = rfd::FileDialog::new()
                .add_filter("Heightmap", &["png", "jpg", "jpeg"])
                .pick_file()
            else {
                return Ok(());
            };
            let result = (|| -> Result<()> {
                let mut reader = image::ImageReader::open(file)?;
                let mut limits = image::Limits::default();
                limits.max_image_width = Some(8192);
                limits.max_image_height = Some(8192);
                reader.limits(limits);
                let image = reader.decode()?.to_luma16();
                p.studio
                    .borrow_mut()
                    .edit_terrain(|t| t.heightmap(&image, t.span() * 0.25))
            })();
            if let Err(e) = result {
                p.status.set(e.to_string());
            }
            p.rebuild()
        })
    }
    pub fn painting(&self) -> bool {
        if self.tab.get() != 1 || self.land.brush.get().is_none() {
            return false;
        }
        let s = self.studio.borrow();
        s.terrain(s.selected).is_some()
    }
    pub fn stroke_sample(&self, uv: Vec2) {
        if let Some(at) = self.studio.borrow_mut().terrain_hit(uv) {
            let mut stroke = self.land.stroke.borrow_mut();
            if stroke.len() < 4096
                && stroke
                    .last()
                    .is_none_or(|p| p.distance(at) >= self.land.radius.get() * 0.24)
            {
                if let Some(previous) = stroke.last().copied() {
                    let n = ((previous.distance(at) / (self.land.radius.get() * 0.4)).ceil()
                        as usize)
                        .min(4096 - stroke.len());
                    for i in 1..n {
                        stroke.push(previous.lerp(at, i as f32 / n as f32));
                    }
                }
                stroke.push(at);
            }
        }
        self.publish()
    }
    pub fn finish_stroke(&self, cancel: bool) -> Result<()> {
        let points = self.land.stroke.take();
        if !cancel
            && !points.is_empty()
            && let Some(tool) = self.land.brush.get()
        {
            let result = self.studio.borrow_mut().paint_terrain(
                &points,
                tool,
                self.land.radius.get(),
                self.land.strength.get(),
            );
            if let Err(e) = result {
                self.status.set(e.to_string());
            }
            self.update_title();
            self.assets()?;
        }
        self.publish();
        Ok(())
    }
}
