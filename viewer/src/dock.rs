//! Positions are relative to the workspace. Keeping the same element IDs
//! preserves focus, editor bindings and the viewport's surface when docking.
use crate::preferences::Preferences;
use anyhow::Result;
use gfx_ui::{
    build::{BuildContext, Widget},
    elements::{Rect, Text},
    ids::ElementId,
    layout::StyleExt,
    lib::taffy::LengthPercentageAuto as Length,
    prelude::*,
    props::{RectShadow, RectShadowLayer},
    var::{State, StateCell},
};
use serde::{Deserialize, Serialize};
use std::{cell::Cell, rc::Rc};
const MIN_WIDTH: [f32; 3] = [226., 324., 288.];
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
enum Dock {
    Left,
    Right,
    Bottom,
    Float(f32, f32),
}

#[test]
fn soft_shadows_follow_floating_panels_only() {
    let ws = Workspace::default();
    let mut layout = Layout::default();
    layout.place(0, Dock::Float(0.4, 0.3));
    ws.layout.set(layout);
    ws.apply();
    let layers = ws.panes[0].shadow.get_ref();
    assert!(layers.iter().filter(|s| s.shadow.std_dev > 0.).count() >= 2);
    assert!(layers.iter().any(|s| s.shadow.std_dev >= 10.));
    assert!(ws.panes[1].shadow.get_ref().is_empty());
    drop(layers);
    ws.layout.set(Layout::default());
    ws.apply();
    assert!(ws.panes[0].shadow.get_ref().is_empty());
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Layout([Dock; 3], [f32; 3], [f32; 3]);
impl Default for Layout {
    fn default() -> Self {
        Self(
            [Dock::Left, Dock::Right, Dock::Bottom],
            [252., 348., 408.],
            [520., 576., 192.],
        )
    }
}
impl Layout {
    fn place(&mut self, i: usize, where_to: Dock) {
        if !matches!(where_to, Dock::Float(..))
            && let Some(other) = self.0.iter().position(|d| *d == where_to)
        {
            self.0.swap(i, other)
        }
        self.0[i] = where_to;
    }
    fn drop_at(&mut self, i: usize, x: f32, y: f32, width: f32, height: f32) {
        let target = if x < 90. {
            Dock::Left
        } else if x > width - 90. {
            Dock::Right
        } else if (height - 70. ..=height).contains(&y) {
            Dock::Bottom
        } else {
            let w = (width - self.1[i]).max(1.);
            let h = (height - self.2[i]).max(1.);
            Dock::Float(
                ((x - self.1[i] * 0.5) / w).clamp(0., 1.),
                ((y - 22.) / h).clamp(0., 1.),
            )
        };
        self.place(i, target)
    }
    fn save(self) -> Result<()> {
        if let Some(p) = Preferences::path() {
            let dir = p.parent().unwrap();
            std::fs::create_dir_all(dir)?;
            let mut temp = tempfile::NamedTempFile::new_in(dir)?;
            serde_json::to_writer(&mut temp, &self)?;
            temp.persist(dir.join("workspace.json"))?;
        }
        Ok(())
    }
    fn load() -> Option<Self> {
        let path = Preferences::path()?.with_file_name("workspace.json");
        let l: Self = serde_json::from_reader(std::fs::File::open(path).ok()?).ok()?;
        l.valid().then_some(l)
    }
    fn valid(&self) -> bool {
        self.0.iter().enumerate().all(|(i, d)| {
            (MIN_WIDTH[i]..=900.).contains(&self.1[i])
                && (144. ..=1200.).contains(&self.2[i])
                && match d {
                    Dock::Float(x, y) => (0. ..=1.).contains(x) && (0. ..=1.).contains(y),
                    _ => !self.0[..i].contains(d),
                }
        })
    }
    fn resize(&mut self, i: usize, dx: f32, dy: f32) {
        let dock = self.0[i];
        if dock != Dock::Bottom {
            self.1[i] =
                (self.1[i] + if dock == Dock::Right { -dx } else { dx }).clamp(MIN_WIDTH[i], 900.);
        }
        if matches!(dock, Dock::Float(..) | Dock::Bottom) {
            self.2[i] =
                (self.2[i] + if dock == Dock::Bottom { -dy } else { dy }).clamp(144., 1200.);
        }
    }
}
// A fine edge, contact penumbra and wider ambient falloff keep dark
// surfaces legible over a textured viewport. Outer layers do not affect hit tests.
pub(crate) fn elevation() -> Vec<RectShadowLayer> {
    use gfx_ui::Color;
    vec![
        RectShadowLayer::new(
            RectShadow::new(0., 0., 0.).outer().spread(1.),
            Color::rgba(196, 211, 232, 0.13),
        ),
        RectShadowLayer::new(
            RectShadow::new(0., 3., 4.).outer().spread(-1.),
            Color::rgba(0, 0, 0, 0.33),
        ),
        RectShadowLayer::new(
            RectShadow::new(0., 10., 15.).outer().spread(-3.),
            Color::rgba(2, 5, 11, 0.54),
        ),
    ]
}
struct BoxState {
    shadow: State<Vec<RectShadowLayer>>,
    left: StateCell<Length>,
    right: StateCell<Length>,
    top: StateCell<Length>,
    bottom: StateCell<Length>,
    grip_x: StateCell<Length>,
    grip_y: StateCell<Length>,
    grip_top: StateCell<Length>,
    grip_right: StateCell<Length>,
}
impl Default for BoxState {
    fn default() -> Self {
        Self {
            shadow: State::default(),
            left: StateCell::new(auto()),
            right: StateCell::new(auto()),
            top: StateCell::new(auto()),
            bottom: StateCell::new(auto()),
            grip_x: StateCell::new(auto()),
            grip_y: StateCell::new(auto()),
            grip_top: StateCell::new(auto()),
            grip_right: StateCell::new(auto()),
        }
    }
}
pub struct Workspace {
    layout: Cell<Layout>,
    panes: [BoxState; 3],
    margins: [StateCell<Length>; 3],
    size: Cell<(f32, f32)>,
    editing: Cell<bool>,
}
impl Default for Workspace {
    fn default() -> Self {
        Self {
            layout: Cell::new(Layout::load().unwrap_or_default()),
            panes: Default::default(),
            size: Cell::new((1440., 800.)),
            editing: Cell::new(true),
            margins: std::array::from_fn(|_| StateCell::new(auto())),
        }
    }
}
impl Workspace {
    fn apply(&self) {
        let (w, h) = self.size.get();
        let layout = self.layout.get();
        let mut space = [0.; 3];
        let limit = (w * 0.34).max(1.);
        for (i, dock) in layout.0.iter().enumerate() {
            match dock {
                Dock::Left => space[0] = layout.1[i].min(limit) + 1.,
                Dock::Right => space[1] = layout.1[i].min(limit) + 1.,
                Dock::Bottom => space[2] = layout.2[i].min(h * 0.5) + 1.,
                _ => {}
            }
        }
        for (i, dock) in layout.0.into_iter().enumerate() {
            let b = &self.panes[i];
            let (left, right, top, bottom) = match dock {
                Dock::Left => (0., w - space[0] + 1., 0., 0.),
                Dock::Right => (w - space[1] + 1., 0., 0., 0.),
                Dock::Bottom => (space[0], space[1], h - space[2] + 1., 0.),
                Dock::Float(x, y) => {
                    let free_x = (w - layout.1[i]).max(0.);
                    let free_y = (h - layout.2[i]).max(0.);
                    (free_x * x, free_x * (1. - x), free_y * y, free_y * (1. - y))
                }
            };
            let floating = matches!(dock, Dock::Float(..));
            if floating == b.shadow.get_ref().is_empty() {
                b.shadow.set(if floating { elevation() } else { vec![] });
            }
            b.left.set(Length::length(left));
            b.right.set(Length::length(right));
            b.grip_x.set(if dock == Dock::Right {
                Length::length(3.)
            } else {
                auto()
            });
            b.grip_right.set(if dock == Dock::Right {
                auto()
            } else {
                Length::length(3.)
            });
            b.grip_top.set(if dock == Dock::Bottom {
                Length::length(3.)
            } else {
                auto()
            });
            b.grip_y.set(if dock == Dock::Bottom {
                auto()
            } else {
                Length::length(3.)
            });
            b.top.set(Length::length(top));
            b.bottom.set(Length::length(bottom));
        }
        for (i, margin) in self.margins.iter().enumerate() {
            margin.set(Length::length(if self.editing.get() {
                space[i]
            } else {
                0.
            }))
        }
    }
    pub fn editing(&self, edit: bool) {
        self.editing.set(edit);
        self.apply();
    }
    pub fn reset(&self) -> Result<()> {
        self.layout.set(Layout::default());
        self.apply();
        self.layout.get().save()
    }
    pub fn bind(
        self: &Rc<Self>,
        ctx: &mut BuildContext,
        body: &mut Rect,
        stage: &mut Rect,
        panes: [(&mut Rect, &mut Text, &mut Rect); 3],
    ) {
        let area = body.id();
        let state = self.clone();
        body.on_layout_update(ctx, move |e| {
            let size = e.size(area)?;
            if state.size.replace(size) != size {
                state.apply()
            }
            Ok(())
        });
        stage
            .margin_left(&self.margins[0])
            .margin_right(&self.margins[1])
            .margin_bottom(&self.margins[2]);
        for (i, (pane, handle, grip)) in panes.into_iter().enumerate() {
            let b = &self.panes[i];
            pane.shadows(&b.shadow)
                .position(absolute())
                .inset_left(&b.left)
                .inset_right(&b.right)
                .inset_top(&b.top)
                .inset_bottom(&b.bottom);
            grip.position(absolute())
                .inset_left(&b.grip_x)
                .inset_right(&b.grip_right)
                .inset_bottom(&b.grip_y)
                .inset_top(&b.grip_top)
                .width(px(13.))
                .height(px(7.))
                .color(gfx_ui::Color::rgb(75, 84, 100))
                .automation_id(format!("Resize panel {i}"));
            self.resize(ctx, grip, i);
            self.drag(ctx, area, handle, i);
        }
        self.apply();
    }
    fn resize(self: &Rc<Self>, ctx: &mut BuildContext, grip: &mut Rect, i: usize) {
        let initial = Rc::new(Cell::new((self.layout.get(), 0., 0.)));
        let saved = initial.clone();
        let state = self.clone();
        grip.on_drag_started(ctx, move |e| {
            saved.set((state.layout.get(), e.event.start_x, e.event.start_y));
            Ok(())
        });
        let start = initial.clone();
        let state = self.clone();
        grip.on_drag(ctx, move |e| {
            let (mut layout, x, y) = start.get();
            layout.resize(i, e.event.x - x, e.event.y - y);
            state.layout.set(layout);
            state.apply();
            Ok(())
        });
        let state = self.clone();
        grip.on_drag_ended(ctx, move |e| {
            if e.event.cancelled {
                state.layout.set(initial.get().0);
                state.apply();
            } else {
                state.layout.get().save()?;
            }
            Ok(())
        });
    }
    fn drag(self: &Rc<Self>, ctx: &mut BuildContext, area: ElementId, handle: &mut Text, i: usize) {
        let state = self.clone();
        let original = Rc::new(Cell::new(self.layout.get()));
        let start = original.clone();
        handle.on_drag_started(ctx, move |_| {
            start.set(state.layout.get());
            Ok(())
        });
        let state = self.clone();
        let snap = original.clone();
        handle.on_drag(ctx, move |e| {
            if let Some((x, y)) = e.global_pos(area) {
                let (w, h) = e.size(area)?;
                let mut layout = snap.get();
                layout.drop_at(i, e.event.x - x, e.event.y - y, w, h);
                state.layout.set(layout);
                state.apply();
            }
            Ok(())
        });
        let state = self.clone();
        handle.on_drag_ended(ctx, move |e| {
            if e.event.cancelled {
                state.layout.set(original.get());
                state.apply();
            } else {
                state.layout.get().save()?;
            }
            Ok(())
        });
    }
}
#[test]
fn dock_swap_float_and_persist() {
    let mut l = Layout::default();
    l.drop_at(0, 1170., 0., 1200., 720.);
    assert_eq!(l.0, [Dock::Right, Dock::Left, Dock::Bottom]);
    l.drop_at(1, 600., 860., 1200., 720.);
    assert!(matches!(l.0[1], Dock::Float(_, 1.)));
    let restored: Layout = serde_json::from_slice(&serde_json::to_vec(&l).unwrap()).unwrap();
    assert_eq!(restored, l);
    l.drop_at(1, 1190., 100., 1200., 720.);
    assert_eq!(l.0[1], Dock::Right);
    assert!(matches!(l.0[0], Dock::Float(..)));
}
#[test]
fn bottom_dock_swaps_and_all_sizes_are_validated() {
    let mut l = Layout::default();
    l.drop_at(1, 512., 710., 1280., 720.);
    assert_eq!(l.0, [Dock::Left, Dock::Bottom, Dock::Right]);
    l.resize(1, 100., 1000.);
    assert_eq!(l.2[1], 144.);
    l.resize(2, -120., 0.);
    assert_eq!(l.1[2], 528.);
    assert!(l.valid());
    l.0[1] = Dock::Right;
    assert!(!l.valid());
    l.0[1] = Dock::Float(f32::NAN, 0.);
    assert!(!l.valid());
}
