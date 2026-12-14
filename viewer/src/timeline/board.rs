//! Native clickable nodes share the same edge list as the game. Drag a
//! node to another node to author a transition. Gold links are blend inputs.
use super::*;
use gfx_ui::{
    build::Widget,
    elements::{CanvasScene, CanvasView},
    lib::peniko::{
        Color,
        kurbo::{Point, Rect},
    },
};
use gfx_ui_shadcn::button::{Button, ButtonEvents, ButtonProps, ButtonSize, ButtonVariant};
use tileink::{Radius, SdfLineCap};
use tileink_runtime::timeline::{Branch, Marker};
fn hit(x: f32, y: f32, n: usize) -> Option<usize> {
    if !(0. ..=1.).contains(&x) || y < 12. {
        return None;
    }
    let col = usize::from(x >= 0.5);
    let id = 2 * ((y - 12.) / 54.) as usize + col;
    (id < n && (0.04..=0.41).contains(&(x - 0.51 * col as f32)) && (y - 12.) % 54. <= 28.)
        .then_some(id)
}
impl Panel {
    pub(super) fn link_state(&self, i: usize, id: usize) -> Result<()> {
        self.change_graph(|a| {
            let mut trigger = String::new();
            let mut n = 1;
            while a.edges.iter().any(|e| e.from == i && e.trigger == trigger) {
                trigger = format!("event_{n}");
                n += 1;
            }
            a.edges.push(Edge {
                from: i,
                to: id,
                trigger,
                fade: 0.2_f32.min(a.tracks[id].duration),
            });
        })
    }
    pub(super) fn state_board(&self, a: &Animator, active: usize) -> Result<()> {
        let p = self.clone();
        let n = a.tracks.len();
        let nodes = a
            .tracks
            .iter()
            .enumerate()
            .map(|(i, t)| {
                format!(
                    "{}{}",
                    if i == a.entry { "▶  " } else { "" },
                    crate::library::shorten(&t.name, 12)
                )
            })
            .collect::<Vec<_>>();
        let edges = a
            .edges
            .iter()
            .map(|e| (e.from, e.to, false))
            .chain(
                a.tracks
                    .iter()
                    .enumerate()
                    .flat_map(|(i, t)| t.blend.iter().map(move |b| (i, b.track, true))),
            )
            .collect::<Vec<_>>();
        self.inspector
            .push_with::<DynChildren, _>(move |board, _| {
                let id = board.id();
                board
                    .width(pct(100.))
                    .height(px(n.div_ceil(2) as f32 * 54. + 6.))
                    .flex_shrink(0.);
                let c = p.theme.tokens.get_val().primary;
                board
                    .handle()
                    .push_with::<CanvasView, _>(move |v, _| {
                        v.width(pct(100.))
                            .height(pct(100.))
                            .automation_id("Animation graph")
                            .scene(CanvasScene::new(move |canvas, m| {
                                let w = m.width as f64;
                                canvas.push_rect(
                                    Rect::new(0., 0., w, m.height as f64),
                                    Radius::all(5.),
                                    Color::from_rgb8(20, 24, 30),
                                );
                                let anchor = |i: usize| {
                                    Point::new(
                                        w * if i.is_multiple_of(2) { 0.41 } else { 0.55 },
                                        26. + (i / 2) as f64 * 54.,
                                    )
                                };
                                for &(src, to, blend) in &edges {
                                    let a = anchor(src);
                                    let b = anchor(to);
                                    let ink = if blend {
                                        Color::from_rgb8(242, 179, 92)
                                    } else if src == active {
                                        Color::from_rgb8(c.r, c.g, c.b)
                                    } else {
                                        Color::from_rgb8(146, 165, 188)
                                    };
                                    let dy = if blend {
                                        6.
                                    } else if src < to {
                                        -3.
                                    } else {
                                        2.
                                    };
                                    let end = Point::new(b.x, b.y + dy);
                                    let mid = w * if src < to { 0.47 } else { 0.49 };
                                    let line = [
                                        Point::new(a.x, a.y + dy),
                                        Point::new(mid, a.y + dy),
                                        Point::new(mid, end.y),
                                        end,
                                    ];
                                    canvas.push_polyline(&line, 1.5, SdfLineCap::Round, ink);
                                    let tip = if end.x > mid { -4. } else { 4. };
                                    canvas.push_polyline(
                                        &[
                                            Point::new(end.x + tip, end.y - 3.),
                                            end,
                                            Point::new(end.x + tip, end.y + 3.),
                                        ],
                                        1.5,
                                        SdfLineCap::Round,
                                        ink,
                                    );
                                }
                                Ok(())
                            }));
                        Ok(())
                    })
                    .map_err(anyhow::Error::from)?;
                for (i, label) in nodes.into_iter().enumerate() {
                    let p = p.clone();
                    board
                        .handle()
                        .push_with::<Button, _>(move |btn, ctx| {
                            let choose = p.clone();
                            btn.configure(
                                ctx,
                                &p.theme,
                                ButtonProps {
                                    label: &label,
                                    size: ButtonSize::Sm,
                                    variant: if i == active {
                                        ButtonVariant::Secondary
                                    } else {
                                        ButtonVariant::Ghost
                                    },
                                    ..Default::default()
                                },
                                ButtonEvents::new(move |_| choose.seek_key(i, 0.)),
                            )?;
                            btn.position(absolute())
                                .inset_left(pct(if i.is_multiple_of(2) { 4. } else { 55. }))
                                .inset_top(px(12. + (i / 2) as f32 * 54.))
                                .width(pct(37.))
                                .height(px(28.))
                                .automation_id(format!("Animation node {i}"));
                            if i != active {
                                btn.surface.color(p.theme.tokens.get_val().card);
                            }
                            btn.surface.clip_children(true);
                            btn.root.on_drag_ended(ctx, move |e| {
                                if !e.event.cancelled
                                    && let Some((x, y)) = e.global_pos(id)
                                    && let Some(dest) =
                                        hit((e.event.x - x) / e.size(id)?.0, e.event.y - y, n)
                                    && dest != i
                                {
                                    p.link_state(i, dest)?;
                                }
                                Ok(())
                            });
                            Ok(())
                        })
                        .map_err(anyhow::Error::from)?;
                }
                Ok(())
            })?;
        Ok(())
    }
    pub(super) fn branch_controls(&self, a: &Animator, i: usize, time: f32) -> Result<()> {
        let t = &a.tracks[i];
        self.group("Animation events")?;
        self.button(&self.inspector, "Add event at playhead", false, move |p| {
            p.change_graph(|a| {
                let list = &mut a.tracks[i].markers;
                list.push(Marker {
                    time,
                    name: format!("event_{}", list.len() + 1),
                });
                list.sort_by(|a, b| a.time.total_cmp(&b.time));
            })
        })?;
        for (k, event) in t.markers.iter().enumerate() {
            self.field(
                format!("{:.3} s", event.time),
                event.name.clone(),
                move |p, text| {
                    p.change_graph(|a| a.tracks[i].markers[k].name = text.trim().to_owned())
                },
            )?;
            self.named_button(
                &self.inspector,
                format!("Remove marker {k}"),
                "Remove event".into(),
                false,
                move |p| {
                    p.change_graph(|a| {
                        a.tracks[i].markers.remove(k);
                    })
                },
            )?;
        }
        if a.tracks.len() < 2 {
            return Ok(());
        }
        self.group("Blend tree")?;
        self.field(
            "Preview".into(),
            self.timeline.get().blend.to_string(),
            move |p, text| {
                let v = text.trim().parse::<f32>()?;
                ensure!((0. ..=1.).contains(&v), "blend must be 0 to 1");
                p.timeline.set(Cursor {
                    blend: v,
                    ..p.timeline.get()
                });
                p.seek_key(i, time)
            },
        )?;
        for (k, b) in t.blend.iter().enumerate() {
            self.field(
                crate::library::shorten(&a.tracks[b.track].name, 12),
                b.threshold.to_string(),
                move |p, text| {
                    let v = text.trim().parse()?;
                    p.change_graph(|a| a.tracks[i].blend[k].threshold = v)
                },
            )?;
            self.named_button(
                &self.inspector,
                format!("Remove blend {k}"),
                "Remove input".into(),
                false,
                move |p| {
                    p.change_graph(|a| {
                        a.tracks[i].blend.remove(k);
                    })
                },
            )?;
        }
        for (j, track) in a.tracks.iter().enumerate() {
            if i == j || t.blend.iter().any(|b| b.track == j) {
                continue;
            }
            self.named_button(
                &self.inspector,
                format!("Blend input {j}"),
                format!("Blend with {}", crate::library::shorten(&track.name, 18)),
                false,
                move |p| {
                    p.change_graph(|a| {
                        let list = &mut a.tracks[i].blend;
                        let scale = list.len() as f32 / (list.len() + 1) as f32;
                        for b in &mut *list {
                            b.threshold *= scale;
                        }
                        list.push(Branch {
                            threshold: 1.,
                            track: j,
                        })
                    })
                },
            )?;
        }
        Ok(())
    }
}
#[test]
fn graph_hit_rejects_gutters() {
    assert_eq!(hit(0.75, 26., 2), Some(1));
    assert_eq!(hit(0.48, 26., 2), None);
    assert_eq!(hit(0.25, 80., 2), None);
}
