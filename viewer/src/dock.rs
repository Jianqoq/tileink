//! Positions are relative to the workspace. Keeping the same element IDs
//! preserves focus, editor bindings and the viewport's surface when docking.
mod layout;
mod monitors;
mod satellite;
use crate::panel::Panel;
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
use layout::{Area, Layout, Placement, STAGE};
pub(super) use satellite::{Action, Hosts, Satellite};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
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
    show: StateCell<bool>,
    tabs: [StateCell<bool>; 3],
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
            show: StateCell::new(false),
            tabs: std::array::from_fn(|_| StateCell::new(false)),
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

impl BoxState {
    fn position(&self, area: Area, size: (f32, f32)) {
        for (inset, d) in [&self.left, &self.right, &self.top, &self.bottom]
            .into_iter()
            .zip(area.insets(size))
        {
            inset.set(Length::length(d));
        }
    }
    fn bind(&self, pane: &mut Rect) {
        pane.visible(&self.show)
            .position(absolute())
            .inset_left(&self.left)
            .inset_right(&self.right)
            .inset_top(&self.top)
            .inset_bottom(&self.bottom);
    }
    fn place(&self, p: Placement, size: (f32, f32), floating: bool, edit: bool) {
        self.show.set(edit && p.show);
        if !p.show {
            return;
        }
        self.position(p.area, size);
        for (tab, visible) in self.tabs.iter().zip(p.tabs) {
            tab.set(visible);
        }
        if floating == self.shadow.get_ref().is_empty() {
            self.shadow.set(if floating { elevation() } else { vec![] });
        }
        let mut cells = [
            (&self.grip_x, &self.grip_right),
            (&self.grip_top, &self.grip_y),
        ];
        for ((lo, hi), reverse) in cells.iter_mut().zip(p.grips) {
            let (lo, hi) = if reverse == Some(true) {
                (lo, hi)
            } else {
                (hi, lo)
            };
            lo.set(Length::length(3.));
            hi.set(auto());
        }
    }
}
pub struct Workspace {
    layout: RefCell<Layout>,
    panes: [BoxState; 3],
    guide: BoxState,
    margins: [StateCell<Length>; 4],
    size: Cell<(f32, f32)>,
    editing: Cell<bool>,
    pub hosts: RefCell<Hosts>,
}
impl Default for Workspace {
    fn default() -> Self {
        Self {
            layout: RefCell::new(Layout::load().unwrap_or_default()),
            panes: Default::default(),
            guide: Default::default(),
            margins: std::array::from_fn(|_| StateCell::new(auto())),
            size: Cell::new((1440., 800.)),
            editing: Cell::new(true),
            hosts: Default::default(),
        }
    }
}
pub(super) const TOOLS: [&str; 3] = ["Hierarchy", "Inspector", "Assets"];
impl Workspace {
    fn apply(&self) {
        let size = self.size.get();
        let layout = self.layout.borrow();
        let panes = layout.arrange(size);
        for (i, b) in self.panes.iter().enumerate() {
            b.place(
                panes[i],
                size,
                layout.floats[i].is_some(),
                self.editing.get(),
            );
        }
        for (m, d) in self.margins.iter().zip(panes[STAGE].area.insets(size)) {
            m.set(Length::length(if self.editing.get() { d } else { 0. }));
        }
    }
    pub fn editing(&self, edit: bool) {
        self.editing.set(edit);
        self.apply();
    }
    fn commit(&self, layout: Layout) -> Result<()> {
        self.layout.replace(layout);
        self.apply();
        self.layout.borrow().save()
    }
    pub fn reset(&self) -> Result<()> {
        self.commit(Layout::default())
    }
    pub fn bind(
        self: &Rc<Self>,
        ctx: &mut BuildContext,
        body: &mut Rect,
        stage: &mut Rect,
        guide: &mut Rect,
        panes: [(&mut Rect, &mut Text, &mut Rect); 3],
    ) {
        let area = body.id();
        let state = self.clone();
        body.on_layout_update(ctx, move |e| {
            let size = e.size(area)?;
            if state.size.replace(size) != size {
                state.apply();
            }
            Ok(())
        });
        stage
            .margin_left(&self.margins[0])
            .margin_right(&self.margins[1])
            .margin_top(&self.margins[2])
            .margin_bottom(&self.margins[3]);
        self.guide.bind(guide);
        guide.color(gfx_ui::Color::rgba(109, 208, 202, 0.22));
        guide.set_pointer_events(gfx_ui::interaction::PointerEvents::None);
        for (i, (pane, handle, grip)) in panes.into_iter().enumerate() {
            let b = &self.panes[i];
            b.bind(pane);
            pane.shadows(&b.shadow);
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
        let initial = Rc::new(RefCell::new((Layout::default(), 0., 0.)));
        let saved = initial.clone();
        let state = self.clone();
        grip.on_drag_started(ctx, move |e| {
            saved.replace((
                state.layout.borrow().clone(),
                e.event.start_x,
                e.event.start_y,
            ));
            Ok(())
        });
        let start = initial.clone();
        let state = self.clone();
        grip.on_drag(ctx, move |e| {
            let (mut layout, x, y) = start.borrow().clone();
            layout.resize(i, e.event.x - x, e.event.y - y);
            state.layout.replace(layout);
            state.apply();
            Ok(())
        });
        let state = self.clone();
        grip.on_drag_ended(ctx, move |e| {
            if e.event.cancelled {
                state.layout.replace(initial.borrow().0.clone());
                state.apply();
            } else {
                state.layout.borrow().save()?;
            }
            Ok(())
        });
    }
    fn drag(self: &Rc<Self>, ctx: &mut BuildContext, area: ElementId, handle: &mut Text, i: usize) {
        // Keep the original widget alive and under capture until the drop commits.
        let pending = Rc::new(RefCell::new(None));
        let drag = pending.clone();
        let state = self.clone();
        handle.on_drag_started(ctx, |_| Ok(()));
        handle.on_drag(ctx, move |e| {
            if let Some((x, y)) = e.global_pos(area) {
                let mut layout = state.layout.borrow().clone();
                let size = e.size(area)?;
                layout.drop_at(i, e.event.x - x, e.event.y - y, size);
                state.guide.position(layout.arrange(size)[i].area, size);
                state.guide.show.set(true);
                drag.replace(Some(layout));
            }
            Ok(())
        });
        let state = self.clone();
        handle.on_drag_ended(ctx, move |e| {
            state.guide.show.set(false);
            if let Some(layout) = pending.take()
                && !e.event.cancelled
            {
                state.commit(layout)?;
            }
            Ok(())
        });
    }
}
impl Panel {
    pub fn tool_tabs(&self, i: usize, row: &mut gfx_ui::elements::DynChildren) -> Result<()> {
        use gfx_ui_shadcn::button::{Button, ButtonEvents, ButtonProps, ButtonSize, ButtonVariant};
        row.flex_direction(flex_row())
            .align_items(align_center())
            .gap(px(2.))
            .flex_shrink(0.);
        for (k, title) in TOOLS.into_iter().chain(["Separate window"]).enumerate() {
            if k == i {
                continue;
            }
            let p = self.clone();
            row.handle().push_with::<Button, _>(move |btn, ctx| {
                let name = if k == 3 {
                    format!("Detach {}", TOOLS[i])
                } else {
                    format!("Show {title} tab")
                };
                let icon = crate::chrome::symbol(title);
                let theme = p.theme.clone();
                if k < 3 {
                    btn.visible(&p.dock.panes[i].tabs[k]);
                }
                btn.configure(
                    ctx,
                    &theme,
                    ButtonProps {
                        label: "",
                        leading_icon: icon.as_deref(),
                        accessible_name: Some(&name),
                        size: ButtonSize::IconSm,
                        variant: ButtonVariant::Ghost,
                        ..Default::default()
                    },
                    ButtonEvents::new(move |_| {
                        if k == 3 {
                            if let Some(tx) = p.sender.get() {
                                tx.send(Action::Open(i))?;
                            }
                        } else {
                            let mut l = p.dock.layout.borrow().clone();
                            l.activate(k);
                            p.dock.commit(l)?;
                        }
                        Ok(())
                    }),
                )?;
                btn.automation_id(name);
                Ok(())
            })?;
        }
        Ok(())
    }
}
#[test]
fn soft_shadows_follow_floating_panels_only() {
    let ws = Workspace::default();
    let mut layout = Layout::default();
    layout.drop_at(0, 530., 240., ws.size.get());
    ws.layout.replace(layout);
    ws.apply();
    let layers = ws.panes[0].shadow.get_ref();
    assert!(layers.iter().filter(|s| s.shadow.std_dev > 0.).count() >= 2);
    assert!(layers.iter().any(|s| s.shadow.std_dev >= 10.));
    assert!(ws.panes[1].shadow.get_ref().is_empty());
    drop(layers);
    ws.layout.replace(Layout::default());
    ws.apply();
    assert!(ws.panes[0].shadow.get_ref().is_empty());
}
