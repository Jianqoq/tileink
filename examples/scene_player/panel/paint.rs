//! Compact immediate-mode controls. Labels and input targets share the same
//! pixel transform, including on small or scrolled windows.
use super::{Action, Cache, Filter, Page, Panel, Reflex, RenderRequest, seeds, threshold, voxel};
use peniko::{
    Color,
    kurbo::{Circle, Point, Rect},
};
use tileink::{Canvas, Radius, TextAttrs, TextFamily, TextLayoutOptions, TextWeight};

const INK: Color = Color::from_rgb8(235, 241, 245);
const SUB: Color = Color::from_rgb8(164, 179, 194);
const MUTED: Color = Color::from_rgb8(110, 124, 137);
const ACCENT: Color = Color::from_rgb8(113, 230, 202);
const EDGE: Color = Color::from_rgb8(55, 66, 78);
const WELL: Color = Color::from_rgb8(16, 22, 29);
const SELECTED: Color = Color::from_rgb8(42, 73, 74);
const HOVER: Color = Color::from_rgb8(54, 66, 80);
const WIDTH: f64 = 388.;
const HEIGHT: f64 = 680.;
const LEFT: f64 = 19.;
const RIGHT: f64 = WIDTH - LEFT;
const CONTROL: f64 = 164.;

struct Draw<'a> {
    panel: &'a mut Panel,
    canvas: &'a mut Canvas,
    frame: &'a RenderRequest,
    cursor: Option<Point>,
    scale: f64,
}

impl Panel {
    pub fn paint(
        &mut self,
        canvas: &mut Canvas,
        f: &RenderRequest,
        api: &str,
        cursor: Option<Point>,
    ) {
        if !self.open {
            return;
        }
        self.targets.clear();
        let [width, height] = f.size.map(f64::from);
        let scale = (width / (WIDTH + 24.)).min((height / (HEIGHT + 32.)).clamp(0.92, 1.15));
        let margin = (16. * scale).round();
        self.max_scroll = (HEIGHT * scale + margin * 2. - height).max(0.);
        self.scroll = self.scroll.min(self.max_scroll);
        self.extent = Rect::new(
            margin,
            margin - self.scroll,
            margin + WIDTH * scale,
            margin - self.scroll + HEIGHT * scale,
        );
        let mut ui = Draw {
            panel: self,
            canvas,
            frame: f,
            cursor,
            scale,
        };
        ui.header(api);
        match ui.panel.page {
            Page::Render => ui.render(),
            Page::Tuning => ui.tuning(),
        }
        ui.footer();
    }
}

impl Draw<'_> {
    fn point(&self, x: f64, y: f64) -> Point {
        let rect = self.panel.extent;
        Point::new(
            (rect.x0 + x * self.scale).round(),
            (rect.y0 + y * self.scale).round(),
        )
    }

    fn rect(&self, x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect::from_points(self.point(x, y), self.point(x + w, y + h))
    }

    fn fill(&mut self, rect: Rect, radius: f64, color: Color) {
        self.canvas
            .push_rect(rect, Radius::all((radius * self.scale) as f32), color);
    }

    fn label(
        &mut self,
        pos: [f64; 2],
        text: &str,
        size: f64,
        color: Color,
        align: f64,
        bold: bool,
    ) {
        let mut attrs = TextAttrs::new().family(TextFamily::Name("Noto Sans"));
        if bold {
            attrs = attrs.weight(TextWeight::BOLD);
        }
        let layout = self.panel.text.layout(
            &mut self.panel.fonts,
            TextLayoutOptions::new(text, (size * self.scale).round() as f32).with_attrs(attrs),
        );
        let b = layout.bounds();
        let p = self.point(pos[0], pos[1]);
        let x = p.x - f64::from(b.x0) - (f64::from(b.x1 - b.x0) * align).round();
        let y = p.y - (f64::from(b.y0 + b.y1) * 0.5).round();
        self.canvas
            .push_text_layout(&layout, Point::new(x, y), color);
    }

    fn target(&mut self, rect: Rect, action: Action) -> bool {
        if !action.enabled(self.frame, self.panel) {
            return false;
        }
        self.panel.targets.push((rect, action));
        self.cursor.is_some_and(|p| rect.contains(p))
    }

    fn group(&mut self, y: f64, name: &str, help: &str) {
        self.label([LEFT, y], name, 11., ACCENT, 0., true);
        self.label([RIGHT, y], help, 11., SUB, 1., false);
    }

    fn line(&mut self, y: f64) {
        self.fill(self.rect(LEFT, y, RIGHT - LEFT, 1.), 0., EDGE);
    }

    fn button(&mut self, rect: Rect, action: Action, label: &str, active: bool) {
        let enabled = action.enabled(self.frame, self.panel);
        let hover = self.target(rect, action);
        self.fill(
            rect,
            5.,
            if hover {
                HOVER
            } else if active {
                SELECTED
            } else {
                WELL
            },
        );
        let color = if !enabled {
            MUTED
        } else if active {
            ACCENT
        } else if hover {
            INK
        } else {
            SUB
        };
        let center = rect.center();
        let pos = [
            (center.x - self.panel.extent.x0) / self.scale,
            (center.y - self.panel.extent.y0) / self.scale,
        ];
        self.label(pos, label, 13., color, 0.5, true);
    }

    fn choice(&mut self, y: f64, name: &str, options: &[(&str, Action)], active: Action) {
        self.label([LEFT, y], name, 14., INK, 0., false);
        let width = (RIGHT - CONTROL) / options.len() as f64;
        for (i, &(label, action)) in options.iter().enumerate() {
            self.button(
                self.rect(CONTROL + i as f64 * width, y - 14., width - 2., 28.),
                action,
                label,
                action == active,
            );
        }
    }

    fn step(&mut self, y: f64, name: &str, label: &str, less: Action, more: Action) {
        self.label([LEFT, y], name, 14., INK, 0., false);
        self.button(self.rect(CONTROL, y - 14., 35., 28.), less, "−", false);
        self.button(self.rect(RIGHT - 37., y - 14., 35., 28.), more, "+", false);
        let enabled = less.enabled(self.frame, self.panel) || more.enabled(self.frame, self.panel);
        self.label(
            [CONTROL.midpoint(RIGHT), y],
            label,
            14.,
            if enabled { INK } else { MUTED },
            0.5,
            true,
        );
    }

    fn toggle(&mut self, y: f64, name: &str, help: &str, action: Action, active: bool) {
        let enabled = action.enabled(self.frame, self.panel);
        let rect = self.rect(LEFT - 6., y - 17., RIGHT - LEFT + 12., 34.);
        let hover = self.target(rect, action);
        if hover {
            self.fill(rect, 6., HOVER);
        }
        self.label(
            [LEFT, y],
            name,
            14.,
            if enabled { INK } else { MUTED },
            0.,
            false,
        );
        self.label([RIGHT - 52., y], help, 12., SUB, 1., false);
        let track = if !enabled {
            WELL
        } else if active {
            ACCENT
        } else {
            EDGE
        };
        self.fill(self.rect(RIGHT - 40., y - 10., 38., 20.), 10., track);
        let center = self.point(if active { RIGHT - 12. } else { RIGHT - 30. }, y);
        self.canvas.push_circle(
            Circle::new(center, 7. * self.scale),
            if !enabled {
                MUTED
            } else if active {
                WELL
            } else {
                INK
            },
        );
    }

    fn header(&mut self, api: &str) {
        let rect = self.panel.extent;
        self.fill(rect.inflate(1., 1.), 12., EDGE);
        self.fill(rect, 11., Color::from_rgba8(26, 33, 42, 251));
        for (i, h) in [12., 20., 16.].into_iter().enumerate() {
            self.fill(self.rect(LEFT + i as f64 * 6., 37. - h, 4., h), 1.5, ACCENT);
        }
        self.label([45., 28.], "Tileink", 18., INK, 0., true);
        let [w, h] = self.frame.size;
        self.label(
            [124., 28.],
            &format!("{}   /   {w} × {h}", api.to_uppercase()),
            12.,
            SUB,
            0.,
            false,
        );
        self.button(
            self.rect(310., 14., 59., 27.),
            Action::Hide,
            "F12  ×",
            false,
        );
        self.line(54.);
        let r = self.panel.stats.readings;
        let gpu = self.panel.stats.gpu_ms().map(|ms| 1000. / ms);
        let ms = |v: f64| {
            if v > 0. {
                format!("{v:.2} ms")
            } else {
                "—".to_owned()
            }
        };
        self.fill(self.rect(193., 73., 1., 69.), 0., EDGE);
        for (x, label, value, color, note) in [
            (
                LEFT,
                "3D GPU",
                gpu,
                ACCENT,
                format!("{}   ·   No UI", ms(r.mean_ms)),
            ),
            (
                211.,
                "Presented",
                r.presented,
                INK,
                "Includes UI and waits".to_owned(),
            ),
        ] {
            self.label([x, 78.], label, 13., SUB, 0., true);
            let number = value.map_or_else(|| "—".into(), |fps| format!("{fps:.1}"));
            self.label([x, 108.], &number, 27., color, 0., true);
            self.label([x + 107., 111.], "FPS", 12., SUB, 0., true);
            self.label([x, 137.], &note, 12., SUB, 0., false);
        }
        for (x, page, title) in [
            (LEFT, Page::Render, "Rendering"),
            (196., Page::Tuning, "Tuning & timing"),
        ] {
            self.button(
                self.rect(x, 162., 173., 32.),
                Action::Page(page),
                title,
                page == self.panel.page,
            );
        }
    }

    fn render(&mut self) {
        use Action::{Bounces, Lighting, Samples};
        let f = self.frame;
        let full = f.trace_percent.unwrap_or(100) == 100;
        self.group(
            218.,
            "PATH TRACING",
            if !self.panel.rr_available {
                "RR unavailable"
            } else if full {
                "Native resolution"
            } else {
                "Sparse lighting"
            },
        );
        self.choice(
            249.,
            "Reconstruction",
            &[
                ("RAW", Action::Filter(Filter::Off)),
                ("RR", Action::Filter(Filter::Rtxpt)),
                ("RR F", Action::Filter(Filter::RtxptF)),
            ],
            Action::Filter(f.filter),
        );
        let samples = match f.samples {
            1 | 2 | 4 | 8 => "Samples / pixel".into(),
            n => format!("SPP  ·  {n}"),
        };
        self.choice(
            285.,
            &samples,
            &[
                ("1", Samples(1)),
                ("2", Samples(2)),
                ("4", Samples(4)),
                ("8", Samples(8)),
            ],
            Samples(f.samples),
        );
        self.step(
            321.,
            "Max bounces",
            &f.bounces.to_string(),
            Bounces(f.bounces.wrapping_sub(1)),
            Bounces(f.bounces + 1),
        );
        self.choice(
            357.,
            "Lighting pixels",
            &[
                ("25%", Lighting(25)),
                ("50%", Lighting(50)),
                ("75%", Lighting(75)),
                ("100%", Lighting(100)),
            ],
            Lighting(f.trace_percent.unwrap_or(100)),
        );
        self.toggle(
            393.,
            "Path roulette",
            if f.bounces < 2 {
                "Requires 2+ bounces"
            } else {
                ""
            },
            Action::Roulette,
            f.path_roulette && f.bounces >= 2,
        );
        self.line(417.);
        self.group(
            438.,
            "INDIRECT LIGHT",
            if Action::Sharc.enabled(f, self.panel) {
                "Independent caches"
            } else {
                "1 SPP, 2+ bounces, 100% lighting"
            },
        );
        self.toggle(
            467.,
            "ORCA",
            if seeds(f) == 100. {
                "Full seeds · bypass"
            } else {
                "Current frame"
            },
            Action::Orca,
            f.cache == Cache::Orca,
        );
        self.toggle(501., "SHaRC", "World-space history", Action::Sharc, f.sharc);
        self.line(524.);
        self.group(
            544.,
            "LATENCY",
            if self.panel.reflex_unavailable {
                "Reflex unavailable"
            } else {
                "Single queue"
            },
        );
        self.choice(
            574.,
            "NVIDIA Reflex",
            &[
                ("Off", Action::Reflex(Reflex::Off)),
                ("On", Action::Reflex(Reflex::On)),
                ("Boost", Action::Reflex(Reflex::Boost)),
            ],
            Action::Reflex(self.panel.reflex),
        );
        self.toggle(
            609.,
            "Queue ahead",
            "One frame",
            Action::Queue,
            f.queue_ahead,
        );
    }

    fn tuning(&mut self) {
        let f = self.frame;
        self.group(218., "IMAGE", "Display compensation");
        let ev = f.display_exposure;
        self.step(
            249.,
            "Exposure",
            &format!("{ev:+.2} EV"),
            Action::Exposure(ev - 0.25),
            Action::Exposure(ev + 0.25),
        );
        let t = threshold(f);
        self.step(
            285.,
            "Roulette limit",
            &format!("{t:.3}"),
            Action::Threshold((t - 0.025).max(0.001)),
            Action::Threshold((t + 0.025).min(1.)),
        );
        self.line(309.);
        self.group(
            330.,
            "ORCA",
            if f.cache == Cache::Orca {
                "100% bypasses ORCA"
            } else {
                "Enable ORCA to adjust"
            },
        );
        let s = seeds(f);
        self.step(
            360.,
            "Seed pixels",
            &format!("{s:.2}%"),
            Action::Seeds((s * 0.5).max(0.01)),
            Action::Seeds((s * 2.).min(100.)),
        );
        let v = voxel(f);
        self.step(
            396.,
            "Cell size",
            &format!("{v:.5}"),
            Action::Voxel(v * 0.5),
            Action::Voxel(v * 2.),
        );
        self.line(421.);
        let r = self.panel.stats.readings;
        let p95 = if r.mean_ms > 0. {
            format!("P95   {:.2} ms", r.p95_ms)
        } else {
            "No timestamp yet".to_owned()
        };
        self.group(444., "3D GPU TIME", &p95);
        for (i, (label, ms)) in ["Setup", "Path tracing", "Reconstruction", "Display"]
            .into_iter()
            .zip(r.stages)
            .enumerate()
        {
            let y = 476. + i as f64 * 30.;
            self.label([LEFT, y], label, 13., INK, 0., false);
            self.fill(self.rect(CONTROL, y - 3., 116., 6.), 3., WELL);
            let time = if r.mean_ms > 0. {
                format!("{ms:.2} ms")
            } else {
                "—".to_owned()
            };
            if ms > 0. {
                self.fill(
                    self.rect(CONTROL, y - 3., (116. * ms / r.mean_ms).max(1.), 6.),
                    3.,
                    ACCENT,
                );
            }
            self.label([RIGHT, y], &time, 13., INK, 1., false);
        }
        self.label(
            [LEFT, 605.],
            &format!("{} renders   ·   UI and presentation excluded", r.samples),
            12.,
            SUB,
            0.,
            false,
        );
    }

    fn footer(&mut self) {
        self.line(632.);
        self.button(
            self.rect(LEFT, 641., 173., 28.),
            Action::Home,
            "Reset camera",
            false,
        );
        self.button(
            self.rect(196., 641., 173., 28.),
            Action::Save,
            "Save PNG",
            false,
        );
    }
}
