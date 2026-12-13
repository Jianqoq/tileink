//! The material tab edits the same program the native PBR pass consumes.
//! A failed connection or compilation leaves the last good preview in place.
mod board;
use crate::{interface::colors::Ink, panel::Panel};
use anyhow::{Context, Result};
use gfx_ui::{build::Widget, layout::StyleExt, prelude::*, var::State};
use gfx_ui_shadcn::input::{Input, InputProps, InputState};
use std::{cell::Cell, sync::Arc};
use tileink::scene3d::pbr::graph::{Graph, LIMIT, Node, Op};
const TILE: &str = "grid=checker(mul(world,6));color=mix(base,rgb(0.98,0.39,0.07),grid)";
const VEINS: &str = "phase=mul(y(world),32);mask=smoothstep(-0.5,0.5,sin(phase));color=mix(base,rgb(0.91,0.72,0.31),mask);metal=mask";
const IDENTITY: &str = "color=base";
const OUTPUTS: [&str; 4] = ["Albedo", "Metalness", "Roughness map", "Emission"];
#[derive(Default)]
pub(crate) struct Editor {
    open: Cell<bool>,
    selected: Cell<usize>,
}
fn label(node: &Node, id: usize) -> String {
    format!("{id:02}   {}", node.op.name())
}
impl Panel {
    pub(crate) fn graph_close(&self) -> Result<()> {
        if self.graph.open.replace(false) {
            self.assets()?;
        }
        Ok(())
    }
    fn graph_select(&self, i: usize) -> Result<()> {
        self.graph.open.set(true);
        self.graph.selected.set(i);
        self.assets()?;
        self.inspect()
    }
    fn graph_apply(&self, mid: usize, g: Graph, i: usize) -> Result<()> {
        if self.studio.borrow().material() != Some(mid) {
            return self.inspect();
        }
        if let Err(e) = g.validate() {
            return self.graph_error(e);
        }
        self.edit(move |s| s.model.materials[mid].shader = Some(Arc::new(g)));
        self.graph_select(i)
    }
    fn graph_error(&self, e: &str) -> Result<()> {
        self.status.set(format!("Shader   ·   {e}"));
        self.inspect()
    }
    fn shader_source(&self, mid: usize, source: &str) -> Result<()> {
        match source.parse::<Graph>() {
            Ok(g) => {
                let i = g.outputs.iter().flatten().next().copied().unwrap_or(0);
                self.graph_apply(mid, g, i)
            }
            Err(e) => {
                self.status.set(format!("Shader   ·   {e}"));
                Ok(())
            }
        }
    }
    pub(crate) fn graph_edit(
        &self,
        mid: usize,
        change: impl FnOnce(&mut Graph) -> std::result::Result<usize, &'static str>,
    ) -> Result<()> {
        let graph = {
            let s = self.studio.borrow();
            s.model.materials.get(mid).and_then(|m| m.shader.clone())
        };
        let Some(mut g) = graph else {
            return self.inspect();
        };
        match change(Arc::make_mut(&mut g)) {
            Ok(selected) => self.graph_apply(mid, Arc::unwrap_or_clone(g), selected),
            Err(e) => self.graph_error(e),
        }
    }
    pub(crate) fn shader_controls(&self, mid: usize, program: Option<&Graph>) -> Result<()> {
        self.group("Material graph")?;
        let has_graph = program.is_some();
        self.action_row(move |p, row| {
            p.button(
                row,
                if has_graph { "Edit nodes" } else { "New graph" },
                p.graph.open.get(),
                move |p| {
                    if has_graph {
                        p.graph_select(p.graph.selected.get())
                    } else {
                        p.shader_source(mid, IDENTITY)
                    }
                },
            )?;
            for (title, src) in [("Checker", TILE), ("Bands", VEINS)] {
                p.button(row, title, false, move |p| p.shader_source(mid, src))?;
            }
            Ok(())
        })?;
        let p = self.clone();
        let src = program.map_or_else(String::new, Graph::source);
        self.caption(
            &self.inspector,
            State::new("Shader source    ·    Enter to compile".into()),
        )?;
        self.inspector.push_with::<Input, _>(move |input, ctx| {
            input.configure(
                ctx,
                &p.theme,
                &InputState::new(src),
                InputProps {
                    accessible_name: "Shader source",
                    ..Default::default()
                },
                crate::properties::submit(&p, move |p, text| p.shader_source(mid, text)),
            )?;
            crate::properties::compact(input);
            input
                .width(pct(100.))
                .min_width(px(0.))
                .flex_shrink(0.)
                .automation_id("Shader source");
            Ok(())
        })?;
        let Some(g) = program.filter(|_| self.graph.open.get()) else {
            return Ok(());
        };
        let i = self.graph.selected.get().min(g.nodes.len() - 1);
        let node = &g.nodes[i];
        let choices = || {
            g.nodes
                .iter()
                .enumerate()
                .map(|(id, node)| (id.to_string(), label(node, id)))
                .collect::<Vec<_>>()
        };
        self.section(&format!("Node   /   {}", label(node, i)))?;
        let options = Op::ALL
            .into_iter()
            .filter(|op| i != 0 || op.arity() == 0)
            .map(|op| (op.name().into(), op.name().into()))
            .collect();
        self.choice("Operation", node.op.name(), options, move |p, k| {
            let op = Op::ALL
                .into_iter()
                .find(|op| op.name() == k)
                .context("unknown operation")?;
            p.graph_edit(mid, |g| {
                let n = g.nodes.get_mut(i).ok_or("missing node")?;
                n.op = op;
                n.inputs.resize(op.arity(), i.saturating_sub(1));
                if op != Op::Constant {
                    n.value = [0.; 3];
                }
                Ok(i)
            })
        })?;
        for (pin, &source) in node.inputs.iter().enumerate() {
            self.choice(
                ["Input A", "Input B", "Input C"][pin],
                &source.to_string(),
                choices()
                    .into_iter()
                    .filter(|(id, _)| id != &i.to_string())
                    .collect(),
                move |p, key| {
                    let from = key.parse()?;
                    p.graph_edit(mid, |g| g.connect(i, pin, from))
                },
            )?;
        }
        if node.op == Op::Constant {
            let [r, g, b] = node.value;
            self.linear_picker(Ink::Constant(mid, i), [r, g, b, 1.])?;
            for (channel, name) in ["R / X", "G / Y", "B / Z"].into_iter().enumerate() {
                self.field(name.into(), node.value[channel].to_string(), move |p, v| {
                    let value = v.trim().parse()?;
                    p.graph_edit(mid, |g| {
                        g.nodes.get_mut(i).ok_or("missing node")?.value[channel] = value;
                        Ok(i)
                    })
                })?;
            }
        }
        self.action_row(move |p, row| {
            p.button(row, "Remove node", false, move |p| {
                p.graph_edit(mid, |g| {
                    g.remove(i)?;
                    Ok(i.saturating_sub(1))
                })
            })?;
            p.button(row, "Clear graph", false, move |p| {
                if p.studio.borrow().material() == Some(mid) {
                    p.edit(|s| s.model.materials[mid].shader = None);
                }
                p.graph_close()?;
                p.inspect()
            })
        })?;
        self.group("Surface outputs")?;
        for (ch, name) in OUTPUTS.into_iter().enumerate() {
            let mut options = choices();
            options.insert(0, ("material".into(), "Use material".into()));
            let key = g.outputs[ch].map_or_else(|| "material".into(), |n| n.to_string());
            self.choice(name, &key, options, move |p, key| {
                let link = if key == "material" {
                    None
                } else {
                    Some(key.parse()?)
                };
                p.graph_edit(mid, |g| {
                    g.outputs[ch] = link;
                    Ok(i)
                })
            })?;
        }
        Ok(())
    }
    pub(crate) fn shader_board(&self) -> Result<bool> {
        if !self.graph.open.get() {
            return Ok(false);
        }
        let s = self.studio.borrow();
        let graph = s
            .material()
            .filter(|_| self.tab.get() == 0)
            .and_then(|mid| Some((mid, s.model.materials[mid].shader.clone()?)));
        let Some((mid, g)) = graph else {
            self.graph.open.set(false);
            return Ok(false);
        };
        self.asset_tabs.clear()?;
        self.button(&self.asset_tabs, "Back to assets", false, |p| {
            p.graph_close()?;
            p.inspect()
        })?;
        let i = self.graph.selected.get().min(g.nodes.len() - 1);
        if g.nodes.len() < LIMIT {
            self.button(&self.asset_tabs, "Add node", true, move |p| {
                p.graph_edit(mid, |g| {
                    g.nodes.push(Node {
                        op: Op::Mul,
                        inputs: vec![i, i],
                        value: [0.; 3],
                    });
                    Ok(g.nodes.len() - 1)
                })
            })?;
        }
        self.caption(
            &self.asset_tabs,
            State::new(format!("  {} / {LIMIT} nodes", g.nodes.len())),
        )?;
        self.draw_graph(mid, g, i)?;
        Ok(true)
    }
}
