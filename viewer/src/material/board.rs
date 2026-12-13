//! A deterministic layered layout keeps fan-out readable after a topological
//! reorder. Connections live in the graph, independently of the panel extent.
use super::*;
use gfx_ui::{
    elements::{CanvasScene, CanvasView, DynChildren},
    lib::peniko::{
        Color,
        kurbo::{Point, Rect},
    },
};
use gfx_ui_shadcn::button::{Button, ButtonEvents, ButtonProps, ButtonSize, ButtonVariant};
use tileink::{Radius, SdfLineCap};
const PITCH: f32 = 33.;
#[derive(Clone, Copy)]
struct Tile {
    x: f32,
    y: f32,
    w: f32,
}
struct Layout {
    tiles: Vec<Tile>,
    height: f32,
}
impl Layout {
    fn new(g: &Graph) -> Self {
        let mut levels = Vec::<usize>::new();
        for n in &g.nodes {
            levels.push(n.inputs.iter().map(|&id| levels[id] + 1).max().unwrap_or(0));
        }
        let last = 1 + levels.iter().max().copied().unwrap_or(0);
        // Place constants beside their first consumer, avoiding wires through
        // unrelated nodes when a long branch feeds a final mix.
        for (i, n) in g.nodes.iter().enumerate().rev() {
            if n.inputs.is_empty() {
                levels[i] = g
                    .nodes
                    .iter()
                    .enumerate()
                    .filter(|(_, n)| n.inputs.contains(&i))
                    .map(|(id, _)| levels[id] - 1)
                    .min()
                    .unwrap_or(last - 1);
            }
        }
        levels.extend([last; 4]);
        let cols = (last + 1).min(5);
        let mut counts = vec![0; last + 1];
        for &l in &levels {
            counts[l] += 1;
        }
        let mut starts = vec![0; last + 1];
        let mut base = 0;
        for (heights, offsets) in counts.chunks(cols).zip(starts.chunks_mut(cols)) {
            let rows = heights.iter().max().copied().unwrap_or(1);
            for (offset, n) in offsets.iter_mut().zip(heights) {
                *offset = 2 * base + rows - n;
            }
            base += rows;
        }
        let span = 1. / cols as f32;
        let tiles = levels
            .into_iter()
            .map(|l| {
                let y = starts[l] as f32 * PITCH * 0.5;
                starts[l] += 2;
                Tile {
                    x: (l % cols) as f32 * span + 0.09 * span,
                    y: y + 3.,
                    w: span * 0.74,
                }
            })
            .collect();
        Self {
            tiles,
            height: base as f32 * PITCH,
        }
    }
    fn hit(&self, x: f32, y: f32) -> Option<usize> {
        self.tiles
            .iter()
            .position(|t| (t.x..=t.x + t.w).contains(&x) && (t.y..t.y + 26.).contains(&y))
    }
}
impl Panel {
    pub(super) fn draw_graph(&self, mid: usize, g: Arc<Graph>, selected: usize) -> Result<()> {
        let panel = self.clone();
        self.assets.push_with::<DynChildren, _>(move |board, _| {
            let layout = std::rc::Rc::new(Layout::new(&g));
            let area = board.id();
            board
                .width(pct(100.))
                .height(px(layout.height))
                .flex_shrink(0.);
            let c = panel.theme.tokens.get_val().primary;
            let accent = Color::from_rgb8(c.r, c.g, c.b);
            let guide = layout.clone();
            let model = g.clone();
            let n = g.nodes.len();
            board
                .handle()
                .push_with::<CanvasView, _>(move |canvas, _| {
                    canvas
                        .width(pct(100.))
                        .height(pct(100.))
                        .flex_shrink(0.)
                        .scene(CanvasScene::new(move |canvas, m| {
                            let width = f64::from(m.width);
                            let h = f64::from(m.height);
                            canvas.push_rect(
                                Rect::new(0., 0., width, h),
                                Radius::all(6.),
                                Color::from_rgb8(22, 26, 32),
                            );
                            for id in 0..guide.tiles.len() {
                                let target = guide.tiles[id];
                                let edges = if id < n {
                                    model.nodes[id].inputs.as_slice()
                                } else {
                                    model.outputs[id - n].as_slice()
                                };
                                for (pin, &source) in edges.iter().enumerate() {
                                    let tile = guide.tiles[source];
                                    let x0 = f64::from(tile.x + tile.w) * width;
                                    let y0 = f64::from(tile.y) + 13.;
                                    let x1 = f64::from(target.x) * width;
                                    let y1 = f64::from(target.y)
                                        + 13.
                                        + (pin as f64 - (edges.len() as f64 - 1.) * 0.5) * 7.;
                                    let ink = if id == selected || source == selected {
                                        accent
                                    } else {
                                        Color::from_rgb8(113, 136, 162)
                                    };
                                    let line: [Point; 21] = std::array::from_fn(|i| {
                                        let t = i as f64 / 20.;
                                        let u = t * t * (3. - 2. * t);
                                        Point::new(x0 + (x1 - x0) * t, y0 + (y1 - y0) * u)
                                    });
                                    canvas.push_polyline(&line, 1.6, SdfLineCap::Round, ink);
                                    for (x, y) in [(x0, y0), (x1, y1)] {
                                        canvas.push_rect(
                                            Rect::new(x - 2.5, y - 2.5, x + 2.5, y + 2.5),
                                            Radius::all(3.),
                                            ink,
                                        );
                                    }
                                }
                            }
                            Ok(())
                        }));
                    Ok(())
                })
                .map_err(anyhow::Error::from)?;
            for (i, &tile) in layout.tiles.iter().enumerate() {
                let p = panel.clone();
                let layout = layout.clone();
                let out = i.checked_sub(n);
                let label = out.map_or_else(
                    || label(&g.nodes[i], i),
                    |ch| ["Albedo", "Metal", "Roughness", "Emission"][ch].into(),
                );
                let active = out.map_or(selected == i, |ch| g.outputs[ch] == Some(selected));
                let target = out.map_or(Some(i), |ch| g.outputs[ch]);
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
                                variant: if active {
                                    ButtonVariant::Secondary
                                } else {
                                    ButtonVariant::Ghost
                                },
                                ..Default::default()
                            },
                            ButtonEvents::new(move |_| {
                                if let Some(j) = target {
                                    choose.graph_select(j)
                                } else {
                                    Ok(())
                                }
                            }),
                        )?;
                        btn.position(absolute())
                            .inset_left(pct(tile.x * 100.))
                            .inset_top(px(tile.y))
                            .width(pct(100. * tile.w))
                            .height(px(26.))
                            .automation_id(format!("Graph {label}"));
                        btn.surface.clip_children(true);
                        if !active {
                            btn.surface.color(if out.is_some() {
                                gfx_ui::Color::rgb(43, 51, 66)
                            } else {
                                p.theme.tokens.get_val().card
                            });
                        }
                        if out.is_none() {
                            btn.root.on_drag_ended(ctx, move |e| {
                                if e.event.cancelled {
                                    return Ok(());
                                }
                                let Some((x, y)) = e.global_pos(area) else {
                                    return Ok(());
                                };
                                let Some(dest) =
                                    layout.hit((e.event.x - x) / e.size(area)?.0, e.event.y - y)
                                else {
                                    return Ok(());
                                };
                                if dest == i {
                                    return Ok(());
                                }
                                p.graph_edit(mid, |g| {
                                    if dest >= n {
                                        g.outputs[dest - n] = Some(i);
                                        Ok(i)
                                    } else {
                                        let count =
                                            g.nodes.get(dest).ok_or("missing node")?.inputs.len();
                                        let local = e.event.y - y - layout.tiles[dest].y;
                                        let pin = ((local / 26. * count as f32) as usize)
                                            .min(count.saturating_sub(1));
                                        g.connect(dest, pin, i)
                                    }
                                })
                            });
                        }
                        Ok(())
                    })
                    .map_err(anyhow::Error::from)?;
            }
            Ok(())
        })?;
        Ok(())
    }
}
#[test]
fn graph_tiles_remain_selectable_across_wrap_and_fanout() {
    for src in [
        IDENTITY,
        VEINS,
        TILE,
        "color=abs(sin(abs(sin(abs(sin(abs(sin(uv))))))))",
    ] {
        let graph = src.parse().unwrap();
        let layout = Layout::new(&graph);
        for (i, tile) in layout.tiles.iter().enumerate() {
            assert_eq!(layout.hit(tile.x + tile.w * 0.5, tile.y + 13.), Some(i));
            assert!(tile.y + 26. <= layout.height && tile.x + tile.w <= 1.);
        }
        assert_eq!(layout.hit(-1., 1.), None);
    }
}
