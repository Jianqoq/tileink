use super::{Run, Screen};
use bevy_ecs::prelude::*;
use peniko::{
    Color, Gradient,
    kurbo::{Circle, Point, Rect},
};
use std::cell::RefCell;
use tileink::{
    Canvas, Radius, TextAttrs, TextContext, TextFamily, TextFontSystem, TextLayoutOptions,
};
use tileink_runtime::bevy_tileink::render::Overlay;

fn sky(c: &mut Canvas, w: f64, h: f64) {
    let gradient = Gradient::new_linear((0., 0.), (0., h)).with_stops([
        Color::from_rgb8(66, 146, 209),
        Color::from_rgb8(186, 231, 241),
        Color::from_rgb8(255, 224, 179),
    ]);
    c.push_rect(Rect::new(0., 0., w, h), Radius::ZERO, &gradient);
    for (r, a) in [(0.116, 27), (0.091, 50), (0.073, 255)] {
        c.push_circle(
            Circle::new((w * 0.75, h * 0.17), h * r),
            Color::from_rgba8(255, 246, 202, a),
        );
    }
    for (x, y, s) in [
        (0.15, 0.23, 0.85),
        (0.53, 0.15, 0.54),
        (0.89, 0.37, 1.),
        (0.24, 0.51, 0.72),
        (0.03, 0.74, 1.3),
        (0.67, 0.63, 0.72),
    ] {
        for (dx, dy, r) in [
            (-0.1, 0.01, 0.046),
            (-0.05, 0., 0.059),
            (0.005, -0.02, 0.08),
            (0.08, 0.004, 0.051),
            (0.129, 0.017, 0.035),
        ] {
            c.push_circle(
                Circle::new((x * w + dx * s * h, y * h + dy * s * h), r * s * h),
                Color::from_rgb8(230, 244, 245),
            );
        }
    }
}
fn moonrise(c: &mut Canvas, w: f64, h: f64) {
    let gradient = Gradient::new_linear((0., 0.), (0., h)).with_stops([
        Color::from_rgb8(17, 25, 73),
        Color::from_rgb8(93, 83, 160),
        Color::from_rgb8(250, 156, 133),
    ]);
    c.push_rect(Rect::new(0., 0., w, h), Radius::ZERO, &gradient);
    for i in 1..127 {
        let x = (i * 569 % 997) as f64 / 997.;
        let y = (i * i * 131 % 631) as f64 / 844.;
        c.push_circle(
            Circle::new((w * x, h * y), if i % 7 == 0 { 1.8 } else { 0.85 }),
            Color::from_rgba8(253, 249, 224, 195),
        );
    }
    for (r, a) in [(0.146, 13), (0.115, 24), (0.089, 242)] {
        c.push_circle(
            Circle::new((w * 0.71, h * 0.255), r * h),
            Color::from_rgba8(255, 235, 193, a),
        );
    }
}
thread_local! {
    static FONTS:RefCell<(TextFontSystem,TextContext)>={
        let mut f=TextFontSystem::new();
        f.db_mut().load_font_data(include_bytes!("../../../src/svg/fonts/NotoSans-Regular.ttf").to_vec());
        RefCell::new((f,TextContext::new()))
    };
}
fn label(c: &mut Canvas, x: f64, y: f64, size: f32, s: &str, color: Color) {
    draw_text(c, x, y, size, s, color, false);
}
fn draw_text(c: &mut Canvas, x: f64, y: f64, size: f32, s: &str, color: Color, center: bool) {
    FONTS.with(|font| {
        let (fonts, text) = &mut *font.borrow_mut();
        let layout = text.layout(
            fonts,
            TextLayoutOptions::new(s, size)
                .with_attrs(TextAttrs::new().family(TextFamily::Name("Noto Sans"))),
        );
        // Glyph IDs belong to this FontSystem. Hand the compositor outlines
        // so a different host font database cannot reinterpret those IDs.
        c.push_text_layout_as_path(
            text,
            fonts,
            &layout,
            Point::new(
                if center {
                    x - f64::from(layout.bounds().x0 + layout.bounds().x1) * 0.5
                } else {
                    x
                },
                y,
            ),
            color,
            peniko::kurbo::Affine::IDENTITY,
            0.12,
        );
    });
}
#[test]
fn game_text_renders_without_the_host_font_database() -> Result<(), Box<dyn std::error::Error>> {
    let mut c = Canvas::new(240, 50, 1.);
    label(&mut c, 8., 6., 20., "Prisms   0 / 5", Color::WHITE);
    let backend = if cfg!(feature = "vulkan") {
        tileink::NativeBackend::Vulkan
    } else if cfg!(feature = "metal") {
        tileink::NativeBackend::Metal
    } else {
        tileink::NativeBackend::Dx12
    };
    let mut renderer = tileink::NativeRenderer::new(backend, 240, 50)?;
    let image = renderer.render_to_image(&c)?.readback()?;
    assert!(
        image
            .rgba8_bytes()
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[3] > 64)
            .count()
            > 130
    );
    Ok(())
}
#[derive(PartialEq, Clone, Copy)]
pub(super) struct HudState {
    screen: Screen,
    night: bool,
    has_night: bool,
    dash: bool,
    best: Option<u64>,
    failed: bool,
    count: usize,
    total: usize,
    guards: usize,
    cleared: usize,
    health: u8,
    hurt: bool,
    ready: bool,
    falls: u32,
    seconds: u32,
}
pub fn update(
    run: Res<Run>,
    profile: Res<super::save::Profile>,
    mut current: Local<Option<HudState>>,
    mut commands: Commands,
) {
    let night = if run.screen == Screen::Title {
        profile.resume.as_ref().is_some_and(|c| c.night)
    } else {
        run.night
    };
    let state = HudState {
        night,
        has_night: run.has_night,
        dash: !run.dash_spent,
        best: profile.best[usize::from(night)],
        failed: profile.failed,
        screen: run.screen,
        count: run.count,
        total: run.total,
        guards: run.guards,
        cleared: run.cleared,
        health: run.health,
        hurt: run.immunity > 0.9,
        ready: run.pulse == 0.,
        falls: run.falls,
        seconds: run.elapsed as u32,
    };
    if *current == Some(state) {
        return;
    }
    *current = Some(state);
    let mut layer =
        Overlay::new(move |c, [width, height]| paint(c, width as f64, height as f64, state));
    layer.background = if night { moonrise } else { sky };
    commands.insert_resource(layer);
}
fn paint(c: &mut Canvas, w: f64, h: f64, s: HudState) {
    let gold = Color::from_rgb8(255, 209, 90);
    let teal = Color::from_rgb8(92, 235, 220);
    let panel = Color::from_rgba8(18, 31, 57, 233);
    let white = Color::WHITE;
    let clock = format!("{:02}:{:02}", s.seconds / 60, s.seconds % 60);
    if s.screen != Screen::Playing {
        let (x, y) = (w / 2., h / 2.);
        c.push_rect(
            Rect::new(0., 0., w, h),
            Radius::ZERO,
            Color::from_rgba8(9, 24, 51, 82),
        );
        let r = Rect::new(x - 186., y - 113., x + 186., y + 112.);
        c.push_rect(
            Rect::new(r.x0, r.y0 + 7., r.x1, r.y1 + 7.),
            Radius::all(28.),
            Color::from_rgba8(9, 24, 51, 40),
        );
        c.push_rect(r, Radius::all(28.), panel);
        let (title, desc) = match s.screen {
            Screen::Title => (
                "Cloudstep",
                format!(
                    "Collect {} prisms and clear {} guardians",
                    s.total, s.guards
                ),
            ),
            Screen::Paused => (
                "Paused",
                format!(
                    "{} / {} prisms     {} / {} guardians     {clock}",
                    s.count, s.total, s.cleared, s.guards
                ),
            ),
            Screen::Down => (
                "Out of energy",
                "Press E near a guardian to send a pulse".into(),
            ),
            Screen::Summit => (
                if s.night {
                    "Moonrise cleared"
                } else {
                    "Summit reached"
                },
                format!(
                    "{clock}     {} falls     {} guardians cleared",
                    s.falls, s.cleared
                ),
            ),
            Screen::Playing => unreachable!(),
        };
        let trail = if s.night {
            "02    /    MOONRISE"
        } else {
            "01    /    SKY GARDEN"
        };
        centered(c, x, y - 92., 12., trail, teal);
        if s.failed {
            centered(
                c,
                x,
                y + 13.,
                12.,
                "Save unavailable   ·   Session only",
                gold,
            );
        } else if s.screen == Screen::Title && s.has_night {
            centered(
                c,
                x,
                y + 13.,
                12.,
                "New run     1   Sky Garden      2   Moonrise",
                gold,
            );
        } else if let Some(ms) = s.best {
            centered(
                c,
                x,
                y + 13.,
                12.,
                &format!(
                    "Best   {:02}:{:02}.{:02}",
                    ms / 60000,
                    ms / 1000 % 60,
                    ms / 10 % 100
                ),
                gold,
            );
        }
        centered(c, x, y - 68., 32., title, white);
        centered(c, x, y - 9., 14., &desc, white);
        return;
    }
    if s.hurt {
        c.push_rect(
            Rect::new(0., 0., w, h),
            Radius::ZERO,
            Color::from_rgba8(255, 73, 56, 53),
        );
    }
    c.push_rect(Rect::new(16., 16., 237., 78.), Radius::all(16.), panel);
    for i in 0..super::combat::HEALTH {
        c.push_circle(
            Circle::new((35. + f64::from(i) * 18., 34.), 6.),
            if i < s.health {
                Color::from_rgb8(255, 112, 96)
            } else {
                Color::from_rgb8(75, 88, 117)
            },
        );
    }
    label(
        c,
        91.,
        24.,
        13.,
        if s.ready {
            "Pulse ready"
        } else {
            "Charging…"
        },
        teal,
    );
    label(
        c,
        29.,
        46.,
        14.,
        &format!(
            "Prisms  {}/{}     Guards  {}/{}",
            s.count, s.total, s.cleared, s.guards
        ),
        white,
    );
    label(
        c,
        175.,
        24.,
        13.,
        "Dash",
        if s.dash {
            gold
        } else {
            Color::from_rgb8(136, 143, 167)
        },
    );
    if w > 355. {
        c.push_rect(
            Rect::new(w - 110., 16., w - 16., 60.),
            Radius::all(16.),
            panel,
        );
        centered(c, w - 63., 26., 16., &clock, white);
    }
    if w > 514. {
        let msg = if s.count == s.total && s.cleared == s.guards {
            "Reach the summit gate"
        } else if s.count == s.total {
            "Return to the remaining guardians"
        } else {
            "WASD  Move     Space  Jump     Shift  Dash     E  Pulse     P  Pause"
        };
        let x = w * 0.5;
        c.push_rect(
            Rect::new(x - 244., h - 56., x + 244., h - 18.),
            Radius::all(14.),
            panel,
        );
        centered(c, x, h - 48., 14., msg, gold);
    }
}
fn centered(c: &mut Canvas, x: f64, y: f64, size: f32, s: &str, color: Color) {
    draw_text(c, x, y, size, s, color, true);
}
