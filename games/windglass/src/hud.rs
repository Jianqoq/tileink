use super::{Journey, Orbit, Stage, Vec2, Vec3Swizzles};
use bevy_ecs::prelude::*;
use peniko::{
    Color,
    kurbo::{Circle, Point, Rect},
};
use std::cell::RefCell;
use tileink::{
    Canvas, Radius, TextAttrs, TextContext, TextFamily, TextFontSystem, TextLayoutOptions,
};
use tileink_runtime::bevy_tileink::render::Overlay;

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

#[derive(Copy, Clone, PartialEq)]
pub(super) struct Map {
    stage: Stage,
    pos: Vec2,
    yaw: f32,
    markers: [Option<Vec2>; 4],
    lit: [bool; 3],
    near: Option<usize>,
    message: Option<&'static str>,
}
pub(super) fn update(
    j: Res<Journey>,
    view: Query<&Orbit>,
    mut last: Local<Option<Map>>,
    mut commands: Commands,
) {
    let map = Map {
        stage: j.stage,
        pos: j.position.xz(),
        yaw: view.single().map_or(0., |v| v.yaw),
        markers: j.stations,
        lit: j.lit,
        near: j.nearby,
        message: j.message.map(|p| p.0),
    };
    if *last == Some(map) {
        return;
    }
    *last = Some(map);
    // The scene's solar direction controls both the visible sky and the light.
    let layer = Overlay::new(move |c, [w, h]| paint(c, w as f64, h as f64, map));
    commands.insert_resource(layer);
}
fn paint(c: &mut Canvas, w: f64, h: f64, m: Map) {
    if w < 216. || h < 145. {
        return;
    }
    let ink = Color::from_rgba8(23, 32, 54, 227);
    let gold = Color::from_rgb8(255, 213, 135);
    let teal = Color::from_rgb8(99, 241, 207);
    let cool = Color::from_rgb8(204, 220, 236);
    let panel = |c: &mut Canvas, x: f64, y: f64, width: f64, height: f64| {
        c.push_rect(
            Rect::new(x, y + 3., x + width, y + height + 3.),
            Radius::all(13.),
            Color::from_rgba8(23, 25, 49, 50),
        );
        c.push_rect(
            Rect::new(x, y, x + width, y + height),
            Radius::all(13.),
            ink,
        );
    };
    let target = match m.stage {
        Stage::Meet => "Speak to Mira",
        Stage::Explore => "Awaken the bells",
        Stage::Return => "Return to Mira",
        Stage::Complete => "The pass is open",
    };
    panel(c, 16., 16., 196., 69.);
    label(c, 31., 26., 11., "W I N D G L A S S", gold);
    label(c, 31., 48., 16., target, Color::WHITE);
    for (i, lit) in m.lit.into_iter().enumerate() {
        c.push_circle(
            Circle::new((159. + i as f64 * 14., 35.), 4.),
            if lit {
                teal
            } else {
                Color::from_rgb8(104, 119, 143)
            },
        );
    }
    if w >= 352. && h >= 206. {
        let center = (w - 74., 74.);
        let dot = |c: &mut Canvas, at: Vec2, size: f64, color| {
            c.push_circle(
                Circle::new((center.0 + at.x as f64, center.1 + at.y as f64), size),
                color,
            );
        };
        dot(c, Vec2::ZERO, 57., ink);
        dot(c, Vec2::ZERO, 46., Color::from_rgba8(102, 157, 161, 46));
        dot(c, Vec2::ZERO, 26., Color::from_rgba8(102, 157, 161, 44));
        let rotate = Vec2::from_angle(m.yaw);
        for (i, marker) in m.markers.into_iter().enumerate() {
            if let Some(point) = marker {
                let loc = rotate.rotate((point - m.pos) * 1.05).clamp_length_max(46.);
                dot(c, loc, 5.5, ink);
                dot(
                    c,
                    loc,
                    3.9,
                    if i == 0 {
                        Color::WHITE
                    } else if m.lit[i - 1] {
                        teal
                    } else {
                        gold
                    },
                );
            }
        }
        dot(c, Vec2::ZERO, 4., teal);
        dot(c, Vec2::new(0., -7.), 2., teal);
        let north = rotate.rotate(Vec2::NEG_Y * 51.);
        draw_text(
            c,
            center.0 + north.x as f64,
            center.1 + north.y as f64 - 7.,
            10.,
            "N",
            cool,
            true,
        );
    }
    let prompt = match (m.stage, m.near) {
        (Stage::Complete, _) => "R   /   Begin again",
        (Stage::Return, Some(0)) => "E   /   Deliver the windglass",
        (_, Some(0)) => "E   /   Talk to Mira",
        (Stage::Explore, Some(i)) if !m.lit[i - 1] => "E   /   Ring the bell",
        _ if w > 515. => "WASD   Move      Shift   Run      Space   Jump      RMB   Look",
        _ => "WASD   Move   /   RMB   Look",
    };
    let note = if w > 460. && h > 238. {
        m.message
    } else {
        None
    };
    let width = if note.is_some() {
        434.
    } else {
        (prompt.len() as f64 * 7.6 + 42.).min(w - 12.)
    };
    let height = if note.is_some() { 75. } else { 41. };
    panel(c, (w - width) * 0.5, h - 19. - height, width, height);
    if let Some(line) = note {
        draw_text(c, w / 2., h - 83., 14., line, Color::WHITE, true);
    }
    draw_text(
        c,
        w / 2.,
        h - 50.,
        13.,
        prompt,
        if m.near.is_some() { gold } else { cool },
        true,
    );
}
