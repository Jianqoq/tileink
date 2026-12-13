use super::Run;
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
thread_local! {
    static FONTS:RefCell<(TextFontSystem,TextContext)>={
        let mut f=TextFontSystem::new();
        f.db_mut().load_font_data(include_bytes!("../../../src/svg/fonts/NotoSans-Regular.ttf").to_vec());
        RefCell::new((f,TextContext::new()))
    };
}
fn label(c: &mut Canvas, x: f64, y: f64, size: f32, s: &str, color: Color) {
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
            Point::new(x, y),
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
type HudState = (usize, usize, bool, u32, u32);

pub fn update(run: Res<Run>, mut current: Local<Option<HudState>>, mut commands: Commands) {
    let state = (run.count, run.total, run.won, run.falls, run.elapsed as u32);
    if *current == Some(state) {
        return;
    }
    *current = Some(state);
    let (count, total, won, falls, seconds) = state;
    let mut layer = Overlay::new(move |c, [width, height]| {
        let (w, h) = (width as f64, height as f64);
        let gold = Color::from_rgb8(255, 205, 82);
        let panel = Color::from_rgba8(18, 31, 57, 220);
        let white = Color::WHITE;
        c.push_rect(Rect::new(16., 16., 178., 66.), Radius::all(15.), panel);
        c.push_circle(Circle::new((42., 41.), 10.), gold);
        c.push_circle(Circle::new((42., 41.), 5.), panel);
        label(
            c,
            62.,
            29.,
            16.,
            &format!("Prisms   {count} / {total}"),
            white,
        );
        if w > 350. {
            c.push_rect(
                Rect::new(w - 113., 16., w - 16., 66.),
                Radius::all(15.),
                panel,
            );
            label(
                c,
                w - 90.,
                29.,
                16.,
                &format!("{:02}:{:02}", seconds / 60, seconds % 60),
                white,
            );
        }
        if won {
            let (x, y) = (w * 0.5, h * 0.5);
            c.push_rect(
                Rect::new(x - 140., y - 72., x + 140., y + 72.),
                Radius::all(18.),
                panel,
            );
            label(c, x - 99., y - 51., 24., "Summit reached!", gold);
            label(
                c,
                x - 95.,
                y - 5.,
                15.,
                &format!("{seconds}s     {falls} falls     {total} prisms"),
                white,
            );
            label(c, x - 81., y + 29., 15., "Press R to play again", white);
        } else if w > 455. {
            let (message, len) = if count == total {
                ("Reach the summit gate", 202.)
            } else if count == 0 {
                ("WASD   Move      Space   Jump      RMB   Orbit", 354.)
            } else {
                ("Collect all prisms     R   Restart", 260.)
            };
            let x = (w - len) * 0.5;
            c.push_rect(
                Rect::new(x, h - 56., w - x, h - 18.),
                Radius::all(14.),
                panel,
            );
            label(c, x + 18., h - 48., 14., message, white);
        }
    });
    layer.background = sky;
    commands.insert_resource(layer);
}
