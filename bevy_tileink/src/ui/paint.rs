//! Shape with a local font database, then publish outlines. A host's font
//! identifiers and glyph cache cannot be shared with a game or a second window.
use super::{Placement, UiFrame};
use bevy_ecs::entity::Entity;
use glam::Vec2;
use peniko::{
    Color,
    kurbo::{Affine, Point, Rect},
};
use std::{cell::RefCell, sync::Arc};
use tileink::{
    Canvas, Radius, TextAlign, TextAttrs, TextContext, TextFamily, TextFontSystem,
    TextLayoutOptions, scene3d::View,
};

#[derive(Default, Clone)]
pub struct Fonts(Arc<Vec<Arc<[u8]>>>);
impl Fonts {
    pub fn add(&mut self, data: impl Into<Arc<[u8]>>) {
        Arc::make_mut(&mut self.0).push(data.into());
    }
}
struct Shaper {
    sources: Fonts,
    db: TextFontSystem,
    text: TextContext,
}
impl Shaper {
    fn new(sources: Fonts) -> Self {
        let mut db = TextFontSystem::new();
        db.db_mut()
            .load_font_data(include_bytes!("../../../src/svg/fonts/NotoSans-Regular.ttf").to_vec());
        for data in sources.0.iter() {
            db.db_mut().load_font_data(data.to_vec());
        }
        Self {
            db,
            text: TextContext::new(),
            sources,
        }
    }
}
thread_local! {static TEXT:RefCell<Option<Shaper>>=const{RefCell::new(None)};}
fn rect(min: Vec2, max: Vec2) -> Rect {
    Rect::new(
        min.x.round().into(),
        min.y.round().into(),
        max.x.round().into(),
        max.y.round().into(),
    )
}
fn color([r, g, b, a]: [u8; 4], enabled: bool) -> Color {
    Color::from_rgba8(r, g, b, if enabled { a } else { a / 2 })
}

impl UiFrame {
    pub fn paint(&self, c: &mut Canvas, size: Vec2, view: View) {
        let layout = self.layout(size, view);
        self.draw(c, &layout, None);
        *self.presented.lock().unwrap() = layout.into_iter().map(|p| p.normalized(size)).collect();
    }
    pub fn preview(&self, c: &mut Canvas, size: Vec2, view: View, selection: Option<Entity>) {
        self.draw(c, &self.layout(size, view), selection);
    }
    fn draw(&self, c: &mut Canvas, layout: &[Placement], selection: Option<Entity>) {
        for &p in layout {
            let node = &self.nodes[&p.entity].node;
            let bounds = rect(p.min, p.min + p.extent);
            let clip = rect(p.clip_min, p.clip_max);
            if clip.width() <= 0. || clip.height() <= 0. {
                continue;
            }
            let radius = Radius::all((node.radius * p.scale).min(0.5 * p.extent.min_element()));
            c.push_clip_sdf_rect_layer(clip, Radius::ZERO);
            let active = self.hover == Some(p.entity);
            let ink = if active { node.accent } else { node.background };
            if ink[3] > 0 {
                c.push_rect(bounds, radius, color(ink, node.enabled));
            }
            if self
                .capture
                .as_ref()
                .is_some_and(|held| held.entity == p.entity)
                && active
            {
                c.push_rect(bounds, radius, Color::from_rgba8(0, 0, 0, 55));
            }
            if node.progress > 0. {
                c.push_clip_sdf_rect_layer(bounds, radius);
                c.push_rect(
                    Rect::new(
                        bounds.x0,
                        bounds.y0,
                        bounds.x0 + bounds.width() * f64::from(node.progress),
                        bounds.y1,
                    ),
                    Radius::ZERO,
                    color(node.accent, node.enabled),
                );
                c.pop_layer();
            }
            let size = (node.font_size * p.scale).min(512.);
            let inner = p.extent - Vec2::splat(2. * node.padding * p.scale);
            if !node.text.is_empty() && size >= 1. && inner.min_element() >= 1. {
                TEXT.with(|cache| {
                    let mut state = cache.borrow_mut();
                    if state.as_ref().is_none_or(|s| {
                        !Arc::ptr_eq(&s.sources.0, &self.fonts.0)
                            && (!s.sources.0.is_empty() || !self.fonts.0.is_empty())
                    }) {
                        *state = Some(Shaper::new(self.fonts.clone()));
                    }
                    let Shaper { db, text, .. } = state.as_mut().unwrap();
                    let shaped = text.layout(
                        db,
                        TextLayoutOptions::new(&node.text, size)
                            .with_size(Some(inner.x), Some(inner.y))
                            .with_alignment(Some(TextAlign::Center))
                            .with_attrs(TextAttrs::new().family(TextFamily::Name(&node.font))),
                    );
                    let bbox = shaped.bounds();
                    if !shaped.is_empty() {
                        let y = bounds.center().y - 0.5 * (f64::from(bbox.y0) + f64::from(bbox.y1));
                        let x = bounds.x0 + f64::from(node.padding * p.scale);
                        c.push_text_layout_as_path(
                            text,
                            db,
                            &shaped,
                            Point::new(x.round(), y.round()),
                            color(node.foreground, node.enabled),
                            Affine::IDENTITY,
                            0.12,
                        );
                    }
                });
            }
            c.pop_layer();
        }
        if let Some(p) = layout.iter().find(|p| Some(p.entity) == selection) {
            let r = rect(p.clip_min, p.clip_max);
            let ink = Color::from_rgb8(68, 224, 216);
            for edge in [
                Rect::new(r.x0, r.y0, r.x1, r.y0 + 1.),
                Rect::new(r.x0, r.y1 - 1., r.x1, r.y1),
                Rect::new(r.x0, r.y0, r.x0 + 1., r.y1),
                Rect::new(r.x1 - 1., r.y0, r.x1, r.y1),
            ] {
                c.push_rect(edge, Radius::ZERO, ink);
            }
        }
    }
}
