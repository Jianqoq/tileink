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
const WIDTHS: [f32; 2] = [240., 348.];
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
enum Dock {
    Left,
    Right,
    Float(f32, f32),
}

#[test]
fn soft_shadows_follow_floating_panels_only() {
    let ws = Workspace::default();
    ws.layout.set(Layout([Dock::Float(0.4, 0.3), Dock::Right]));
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
struct Layout([Dock; 2]);
impl Default for Layout {
    fn default() -> Self {
        Self([Dock::Left, Dock::Right])
    }
}
impl Layout {
    fn place(&mut self, i: usize, where_to: Dock) {
        if !matches!(where_to, Dock::Float(..)) && self.0[1 - i] == where_to {
            self.0.swap(i, 1 - i)
        }
        self.0[i] = where_to;
    }
    fn drop_at(&mut self, i: usize, x: f32, y: f32, width: f32, height: f32) {
        let target = if x < 90. {
            Dock::Left
        } else if x > width - 90. {
            Dock::Right
        } else {
            let w = (width - WIDTHS[i]).max(1.);
            let h = (height - 540.).max(1.);
            Dock::Float(
                ((x - WIDTHS[i] * 0.5) / w).clamp(0., 1.),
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
        if l.0[0]==l.0[1]||l.0.iter().any(|v|matches!(v,Dock::Float(x,y) if !(0.0..=1.).contains(x)||!(0.0..=1.).contains(y))){return None}
        Some(l)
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
}
impl Default for BoxState {
    fn default() -> Self {
        Self {
            shadow: State::default(),
            left: StateCell::new(auto()),
            right: StateCell::new(auto()),
            top: StateCell::new(auto()),
            bottom: StateCell::new(auto()),
        }
    }
}
pub struct Workspace {
    layout: Cell<Layout>,
    panes: [BoxState; 2],
    margins: [StateCell<Length>; 2],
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
        let mut space = [0.; 2];
        let (w, h) = self.size.get();
        for (i, dock) in self.layout.get().0.into_iter().enumerate() {
            let b = &self.panes[i];
            let (left, right, top, bottom) = match dock {
                Dock::Left => {
                    space[0] = WIDTHS[i] + 1.;
                    (Length::length(0.), auto(), 0., 0.)
                }
                Dock::Right => {
                    space[1] = WIDTHS[i] + 1.;
                    (auto(), Length::length(0.), 0., 0.)
                }
                Dock::Float(x, y) => {
                    let free = (h - 540.).max(0.);
                    (
                        Length::length(x * (w - WIDTHS[i]).max(0.)),
                        auto(),
                        y * free,
                        (1. - y) * free,
                    )
                }
            };
            let floating = matches!(dock, Dock::Float(..));
            if floating == b.shadow.get_ref().is_empty() {
                b.shadow.set(if floating { elevation() } else { vec![] });
            }
            b.left.set(left);
            b.right.set(right);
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
        panes: [(&mut Rect, &mut Text); 2],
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
            .margin_right(&self.margins[1]);
        for (i, (pane, handle)) in panes.into_iter().enumerate() {
            let b = &self.panes[i];
            pane.shadows(&b.shadow)
                .position(absolute())
                .width(px(WIDTHS[i]))
                .inset_left(&b.left)
                .inset_right(&b.right)
                .inset_top(&b.top)
                .inset_bottom(&b.bottom);
            self.drag(ctx, area, handle, i);
        }
        self.apply();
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
    assert_eq!(l.0, [Dock::Right, Dock::Left]);
    l.drop_at(1, 600., 860., 1200., 720.);
    assert!(matches!(l.0[1], Dock::Float(_, 1.)));
    let restored: Layout = serde_json::from_slice(&serde_json::to_vec(&l).unwrap()).unwrap();
    assert_eq!(restored, l);
    l.drop_at(1, 1190., 100., 1200., 720.);
    assert_eq!(l.0[1], Dock::Right);
    assert!(matches!(l.0[0], Dock::Float(..)));
}
