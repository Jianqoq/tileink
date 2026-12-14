//! The GPU is allowed to trail the UI. Only completed frames are sampled,
//! keyed by their submission start so a repaint cannot duplicate a sample.
use crate::panel::Panel;
use anyhow::Result;
use gfx_ui::{
    build::{BuildContext, Widget},
    elements::{CanvasScene, DynChildrenHandle},
    input::MouseButton,
    layout::StyleExt,
    lib::peniko::{Color, kurbo::Rect},
    prelude::*,
    var::{State, StateCell},
};
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    time::Duration,
};
use tileink::{NativeMemory, Radius};
use tileink_runtime::gpu::FrameProfile;

const LIMIT: usize = 120;
const ROWS: usize = 6;
type Sample = (FrameProfile, Option<NativeMemory>);
#[derive(Default)]
struct History(VecDeque<Sample>);
impl History {
    fn record(&mut self, frame: &FrameProfile, memory: Option<NativeMemory>) -> bool {
        if self.0.back().is_some_and(|(f, _)| f.start >= frame.start) {
            return false;
        }
        if self.0.len() == LIMIT {
            self.0.pop_front();
        }
        self.0.push_back((frame.clone(), memory));
        true
    }
}
pub struct Profiler {
    pub open: StateCell<bool>,
    bar: DynChildrenHandle,
    game: Cell<bool>,
    history: [RefCell<History>; 2],
    frozen: Cell<Option<usize>>,
    page: Cell<usize>,
    resources: Cell<bool>,
    columns: [State<String>; 4],
    stats: State<String>,
    summary: State<String>,
    chart: State<CanvasScene>,
}
impl Profiler {
    pub fn new(bar: DynChildrenHandle) -> Self {
        Self {
            open: StateCell::new(false),
            bar,
            game: Cell::new(false),
            history: Default::default(),
            frozen: Cell::new(None),
            page: Cell::new(0),
            resources: Cell::new(false),
            columns: Default::default(),
            summary: State::default(),
            stats: State::default(),
            chart: State::new(CanvasScene::default()),
        }
    }
    pub fn sampling(&self) -> bool {
        self.open.get_val() && self.frozen.get().is_none()
    }
    fn history(&self) -> &RefCell<History> {
        &self.history[self.game.get() as usize]
    }
    fn display(&self) {
        let history = self.history().borrow();
        let frames = &history.0;
        let at = self.frozen.get().unwrap_or(frames.len().saturating_sub(1));
        let Some((f, memory)) = frames.get(at) else {
            self.summary.set(String::new());
            self.stats.set("Waiting for GPU completion".to_owned());
            for col in &self.columns {
                col.set(String::new());
            }
            self.chart.set(CanvasScene::default());
            return;
        };
        let pages = f.passes.len().div_ceil(ROWS).max(1);
        let page = self.page.get() % pages;
        let mut names = format!("Pass   {} / {}", page + 1, pages);
        let mut cpu = "CPU ms".to_owned();
        let mut gpu = "GPU ms".to_owned();
        let mut commands = "Draws".to_owned();
        let resources = self.resources.get();
        let mut links = Vec::new();
        let mut spans = vec![];
        if resources {
            cpu = "Img MiB".into();
            gpu = "Buf MiB".into();
            commands = "From".into();
        }
        let mut elapsed = 0.;
        let ms = |d: Duration| d.as_secs_f64() * 1000.;
        let clock = |v: Option<Duration>| v.map_or("—".into(), |d| format!("{:.3}", ms(d)));
        let mut timed = true;
        for (i, p) in f.passes.iter().enumerate() {
            let start = elapsed;
            if let Some(g) = p.gpu {
                elapsed += ms(g);
            } else {
                timed = false;
            }
            if i / ROWS == page {
                if resources {
                    let value = |b: u64| format!("{:.2}", b as f64 / 1048576.);
                    let upstream = p
                        .dependencies
                        .iter()
                        .take(2)
                        .map(|v| (v + 1).to_string())
                        .collect::<Vec<_>>()
                        .join(",");
                    let suffix = if p.dependencies.len() > 2 { "+" } else { "" };
                    names += &format!("\n{}  {}", i + 1, p.label);
                    cpu += &format!("\n{}", value(p.memory.images));
                    gpu += &format!("\n{}", value(p.memory.buffers));
                    commands += &format!("\n{upstream}{suffix}");
                    links.push((
                        i,
                        p.dependencies.clone(),
                        p.memory.transient,
                        p.memory.uploads,
                    ));
                } else {
                    names += &format!("\n{}", p.label);
                    cpu += &format!("\n{:.3}", ms(p.cpu));
                    gpu += &format!("\n{}", clock(p.gpu));
                    commands += &format!("\n{}", p.draws);
                }
                spans.push((
                    ms(p.offset),
                    ms(p.cpu),
                    start,
                    if timed { elapsed - start } else { 0. },
                ));
            }
        }
        for (col, val) in self.columns.iter().zip([names, cpu, gpu, commands]) {
            col.set(val);
        }
        self.summary.set(format!(
            "  CPU {:.2} ms     GPU {} ms     ·     Frame {} / {}",
            ms(f.cpu),
            clock(f.gpu()),
            at + 1,
            frames.len()
        ));
        let mib = |b: u64| b as f64 / 1048576.;
        let device = memory.map_or_else(
            || "GPU heap unavailable".to_string(),
            |m| {
                format!(
                    "Heap {:.0} / {:.0} MiB",
                    mib(m.used_bytes),
                    mib(m.budget_bytes)
                )
            },
        );
        if !resources {
            self.stats.set(format!("{} × {}    ·    {} draws    ·    {} tris    ·    {} meshes    ·    {} images    ·    {} materials    ·    {} poses    ·    Targets {:.1} MiB    ·    {device}",
            f.size[0],f.size[1],f.draws(),f.scene.triangles,f.meshes,f.images,f.materials,f.poses,mib(f.attachment_bytes)));
        } else {
            let upload: u64 = f.passes.iter().map(|p| p.memory.uploads).sum();
            let scratch = f
                .passes
                .iter()
                .map(|p| p.memory.transient)
                .max()
                .unwrap_or(0);
            let cost = if let Some((i, time)) = f
                .passes
                .iter()
                .enumerate()
                .filter_map(|(i, p)| p.gpu.map(|t| (i, t)))
                .max_by_key(|(_, t)| *t)
            {
                format!(
                    "GPU max #{} {} {:.2} ms",
                    i + 1,
                    f.passes[i].label,
                    ms(time)
                )
            } else {
                "GPU timestamps unavailable".to_owned()
            };
            self.stats.set(format!(
                "{cost}  ·  Uploads {:.2} MiB  ·  Peak temporary {:.2} MiB  ·  {device}",
                mib(upload),
                mib(scratch)
            ));
        }
        let bars: Vec<_> = frames
            .iter()
            .map(|(s, _)| (ms(s.cpu), s.gpu().map(ms)))
            .collect();
        let peak = bars
            .iter()
            .map(|(c, g)| c.max(g.unwrap_or_default()))
            .fold(0.01, f64::max);
        let span = ms(f.cpu).max(elapsed).max(0.001);
        self.chart.set(CanvasScene::new(move |canvas, m| {
            let w = f64::from(m.width);
            let h = f64::from(m.height);
            let teal = Color::from_rgb8(99, 215, 192);
            let blue = Color::from_rgb8(117, 169, 255);
            let mut strip = |x: f64, y: f64, dx: f64, dy: f64, c| {
                canvas.push_rect(Rect::new(x, y, x + dx, y + dy), Radius::all(1.), c);
            };
            if resources {
                // Source dots, orthogonal edges and destination bars follow
                // the pass rows. Off-page producers remain numbered in From.
                let scale = links.iter().map(|v| v.2.max(v.3)).max().unwrap_or(1).max(1) as f64;
                for (i, from, scratch, upload) in &links {
                    let y = 26. + (i % ROWS) as f64 * 18.;
                    let x = 8. + (i % ROWS) as f64 * w * 0.055;
                    for &src in from.iter().filter(|v| **v / ROWS == page) {
                        let sy = 26. + (src % ROWS) as f64 * 18.;
                        let sx = 8. + (src % ROWS) as f64 * w * 0.055;
                        strip(sx, sy, (x - sx).max(1.), 1., blue);
                        strip(x, sy, 1., y - sy, blue);
                    }
                    strip(x - 2., y - 2., 5., 5., teal);
                    for (b, offset, color) in [(*scratch, -4., blue), (*upload, 2., teal)] {
                        if b > 0 {
                            strip(
                                w * 0.42,
                                y + offset,
                                (w * 0.57 * b as f64 / scale).max(1.),
                                4.,
                                color,
                            );
                        }
                    }
                }
            } else {
                for i in 0..=4 {
                    strip(
                        w * i as f64 / 4.,
                        18.,
                        1.,
                        h - 18.,
                        Color::from_rgb8(51, 57, 69),
                    );
                }
                for (i, &(t, c, s, g)) in spans.iter().enumerate() {
                    let y = 21. + i as f64 * 18.;
                    for (x, width, y, ink) in [(t, c, y, blue), (s, g, y + 6., teal)] {
                        if width > 0. {
                            strip(w * x / span, y, (w * width / span).max(1.), 4., ink);
                        }
                    }
                }
            }
            let step = w / LIMIT as f64;
            for (i, (cpu, gpu)) in bars.iter().enumerate() {
                let x = (LIMIT - bars.len() + i) as f64 * step;
                if i == at {
                    strip(x, 0., step, 16., Color::from_rgb8(106, 116, 132));
                }
                for (d, color) in [(*cpu, blue), (gpu.unwrap_or_default(), teal)] {
                    let value = 14. * d / peak;
                    if value > 0. {
                        strip(x, 16. - value, (step - 1.).max(1.), value, color);
                    }
                }
            }
            Ok(())
        }));
    }
}
impl Panel {
    pub fn collect_profile(&self, memory: Option<NativeMemory>) {
        let p = &self.profiler;
        if !p.sampling() {
            return;
        }
        let studio = self.studio.borrow();
        let playback = self.transport.game.borrow();
        for (i, show) in [&self.views.scene_visible, &self.views.game_visible]
            .into_iter()
            .enumerate()
        {
            if !show.get_val() {
                continue;
            }
            let sample = if self.transport.editing.get_val() {
                studio.profiles(i == 1)
            } else {
                playback.profiles(i == 1)
            };
            let mut history = p.history[i].borrow_mut();
            let mut changed = false;
            for f in sample.into_iter().flatten() {
                changed |= history.record(f, memory);
            }
            drop(history);
            if changed && p.game.get() == (i == 1) {
                p.display();
            }
        }
    }
    pub fn profiler_tools(&self) -> Result<()> {
        let p = &self.profiler;
        if !p.open.get_val() {
            return Ok(());
        }
        let bar = &p.bar;
        bar.clear()?;
        if !self.views.split.get_val() && p.game.get() != self.views.game_visible.get_val() {
            p.game.set(self.views.game_visible.get_val());
            p.frozen.set(None);
        }
        for (game, label, shown) in [
            (false, "Scene", &self.views.scene_visible),
            (true, "Game", &self.views.game_visible),
        ] {
            if shown.get_val() {
                self.named_button(
                    bar,
                    format!("Profile {label}"),
                    label.into(),
                    p.game.get() == game,
                    move |panel| {
                        let p = &panel.profiler;
                        p.game.set(game);
                        p.frozen.set(None);
                        p.page.set(0);
                        panel.profiler_tools()?;
                        panel.samples.set(3);
                        panel.publish();
                        Ok(())
                    },
                )?;
            }
        }
        let frozen = p.frozen.get().is_some();
        self.button(
            bar,
            if frozen { "Live" } else { "Freeze" },
            frozen,
            |panel| {
                let p = &panel.profiler;
                if p.frozen.take().is_none() {
                    p.frozen.set(p.history().borrow().0.len().checked_sub(1));
                } else {
                    panel.samples.set(3);
                    panel.publish();
                }
                panel.profiler_tools()
            },
        )?;
        self.button(bar, "Resources", p.resources.get(), |panel| {
            let p = &panel.profiler;
            p.resources.set(!p.resources.get());
            panel.profiler_tools()
        })?;
        self.button(bar, "Next passes", false, |panel| {
            let p = &panel.profiler;
            p.page.set(p.page.get().wrapping_add(1));
            p.display();
            Ok(())
        })?;
        self.caption(bar, p.summary.clone())?;
        p.display();
        Ok(())
    }
}
impl crate::Viewer {
    pub fn bind_profiler(&mut self, ctx: &mut BuildContext, panel: &Panel) {
        let p = &panel.profiler;
        let t = panel.theme.tokens.get_val();
        self.perf
            .visible(&p.open)
            .flex_direction(flex_column())
            .pad(px(8.))
            .gap(px(4.))
            .flex_shrink(0.)
            .color(t.background)
            .clip_children(true);
        self.perf_tools
            .flex_direction(flex_row())
            .align_items(align_center())
            .gap(px(4.))
            .height(px(26.));
        self.perf_plot
            .flex_direction(flex_row())
            .height(px(126.))
            .gap(px(12.))
            .clip_children(true);
        for (i, (col, w)) in [
            (&mut self.perf_names, 124.),
            (&mut self.perf_cpu, 60.),
            (&mut self.perf_gpu, 60.),
            (&mut self.perf_draws, 48.),
        ]
        .into_iter()
        .enumerate()
        {
            col.width(px(w))
                .flex_shrink(0.)
                .text(&p.columns[i])
                .font_size(12.)
                .line_height(18.)
                .family(gfx_ui_shadcn::theme::FONT_FAMILY)
                .color(match i {
                    1 => gfx_ui::Color::rgb(117, 169, 255),
                    2 => gfx_ui::Color::rgb(99, 215, 192),
                    _ => t.foreground,
                });
        }
        self.perf_names.automation_id("Pass labels");
        self.perf_names.semantics_handle().set_name(&p.columns[0]);
        self.perf_stats.automation_id("Profile counters");
        self.perf_stats.semantics_handle().set_name(&p.stats);
        self.perf_stats
            .height(px(16.))
            .text(&p.stats)
            .font_size(11.)
            .line_height(16.)
            .family(gfx_ui_shadcn::theme::FONT_FAMILY)
            .color(t.muted_foreground);
        self.perf_graph
            .flex_grow(1.)
            .min_width(px(0.))
            .scene(&p.chart)
            .automation_id("Frame history");
        let panel = panel.clone();
        self.perf_graph
            .on_clicked(ctx, MouseButton::Left, move |e| {
                if let Some((x, y)) = e.global_pos(e.event.id)
                    && e.event.y - y <= 18.
                {
                    let p = &panel.profiler;
                    let n = p.history().borrow().0.len();
                    let pos =
                        (LIMIT as f32 * (e.event.x - x) / e.size(e.event.id)?.0.max(1.)) as usize;
                    if let Some(i) = pos.checked_sub(LIMIT - n).filter(|&i| i < n) {
                        p.frozen.set(Some(i));
                        panel.profiler_tools()?;
                    }
                }
                Ok(())
            });
    }
}
#[test]
fn history_bounds_retention_and_deduplicates_completed_frames() {
    let mut h = History::default();
    let mut f = FrameProfile {
        start: std::time::Instant::now(),
        cpu: Duration::ZERO,
        passes: vec![],
        size: [3, 7],
        scene: Default::default(),
        attachment_bytes: 0,
        meshes: 0,
        images: 0,
        materials: 0,
        instances: 0,
        poses: 0,
    };
    for _ in 0..LIMIT + 3 {
        assert!(h.record(&f, None));
        assert!(!h.record(&f, None));
        f.start += Duration::from_millis(1);
    }
    assert_eq!(h.0.len(), LIMIT);
    assert_eq!(
        h.0[0].0.start,
        f.start - Duration::from_millis(LIMIT as u64)
    );
}
