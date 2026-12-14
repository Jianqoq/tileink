//! Build the visible order from parent links, never from numeric ID ranges.
//! An iterative walk also handles deep imported hierarchies without recursion.
use crate::panel::Panel;
use anyhow::Result;
use gfx_ui::{
    build::Widget,
    elements::{DynChildren, Rect},
    layout::StyleExt,
    macros::component,
    prelude::*,
};
use gfx_ui_shadcn::{
    button::{Button, ButtonEvents, ButtonProps, ButtonSize, ButtonVariant},
    checkable::ChangeDecision,
    context_menu::*,
};
use tileink_runtime::{editor::Batch, studio::Studio};

pub const PAGE: usize = 128;
pub struct Row {
    pub index: usize,
    pub depth: usize,
    pub branch: bool,
}

fn flatten(parents: &[Option<usize>], closed: impl Fn(usize) -> bool) -> Vec<Row> {
    let mut children = vec![vec![]; parents.len()];
    let mut stack = vec![];
    for (i, p) in parents.iter().enumerate().rev() {
        if let Some(parent) = *p {
            children[parent].push(i);
        } else {
            stack.push((i, 0));
        }
    }
    let mut rows = Vec::new();
    while let Some((index, depth)) = stack.pop() {
        rows.push(Row {
            index,
            depth,
            branch: !children[index].is_empty(),
        });
        if !closed(index) {
            stack.extend(children[index].iter().map(|&i| (i, depth + 1)));
        }
    }
    rows
}
impl Panel {
    pub fn visible_nodes(&self, s: &Studio) -> Vec<Row> {
        let query = self.query.borrow();
        if !query.is_empty() {
            return s
                .search_entities(&query)
                .into_iter()
                .map(|index| Row {
                    index,
                    depth: 0,
                    branch: false,
                })
                .collect();
        }
        let folded = self.folded.borrow();
        let parents = (0..s.scene.len())
            .map(|i| s.scene.parent(i))
            .collect::<Vec<_>>();
        flatten(&parents, |i| folded.contains(&s.scene.object(i).id))
    }
    pub fn reveal(&self, index: usize) -> Result<()> {
        let s = self.studio.borrow();
        let mut parent = s.scene.parent(index);
        while let Some(i) = parent {
            self.folded.borrow_mut().remove(&s.scene.object(i).id);
            parent = s.scene.parent(i);
        }
        let pos = self
            .visible_nodes(&s)
            .iter()
            .position(|r| r.index == index)
            .unwrap_or_default();
        self.page.set(pos / PAGE);
        drop(s);
        self.nodes()?;
        let step = if self.settings.values.get().compact {
            27.
        } else {
            31.
        };
        self.hosted()
            .tree_scroll
            .scroll_to(0., (pos % PAGE).saturating_sub(5) as f32 * step)?;
        Ok(())
    }
    fn row_command(&self, index: usize, cmd: &str) -> Result<()> {
        if !self.transport.editing.get_val() || self.gesture.get().is_some() {
            return Ok(());
        }
        if !self.selection.borrow().contains(&index) || cmd == "Focus" {
            self.select(index)?;
        }
        match cmd {
            "Focus" => self.navigate(|s| s.focus(true)),
            "Duplicate" => self.batch_edit(Batch::Duplicate)?,
            "Delete" => self.batch_edit(Batch::Delete)?,
            "Hide" | "Show" => self.batch_edit(Batch::Visible(cmd == "Show"))?,
            _ => unreachable!(),
        }
        Ok(())
    }
}
#[component(hierarchy:row {owner disclosure trigger visibility})]
struct Node {
    #[child]
    row: Rect,
    #[child]
    owner: ContextMenu,
    #[child]
    disclosure: Button,
    #[child]
    trigger: ContextMenuTrigger<Button>,
    #[child]
    visibility: Button,
}
impl Panel {
    pub fn tree_item(&self, r: &Row, label: String, shown: bool, active: bool) -> Result<()> {
        let index = r.index;
        let id = self.studio.borrow().scene.object(index).id;
        let hidden = !self.studio.borrow().scene.object(index).visible;
        let selected = self.studio.borrow().selected == index;
        let folded = self.folded.borrow().contains(&id);
        let branch = r.branch;
        let panel = self.clone();
        let depth = r.depth;
        self.tree.push_with::<Node, _>(move |node, ctx| {
            let action = if hidden { "Show" } else { "Hide" };
            let h = if panel.settings.values.get().compact {
                24.
            } else {
                28.
            };
            node.row
                .flex_direction(flex_row())
                .align_items(align_center())
                .height(px(h))
                .flex_shrink(0.)
                .width(pct(100.))
                .pad_left(px(depth.min(5) as f32 * 11.));
            let menu = node.owner.context();
            let context = panel.clone();
            node.owner.configure::<DynChildren, _>(
                ctx,
                &panel.theme,
                &ContextMenuState::default(),
                Default::default(),
                Default::default(),
                move |popup, _, menu| {
                    popup
                        .surface_mut()
                        .min_width(px(158.))
                        .shadows(crate::dock::elevation())
                        .automation_id("Object actions");
                    for name in ["Focus", "Duplicate", action, "Delete"] {
                        let p = context.clone();
                        let menu = menu.clone();
                        popup
                            .body()
                            .push_with::<ContextMenuItem, _>(move |item, ctx| {
                                let theme = p.theme.clone();
                                let target = p.clone();
                                item.configure(
                                    ctx,
                                    &theme,
                                    &menu,
                                    ContextMenuItemProps::new(name),
                                    ContextMenuItemEvents::new(move |_| {
                                        target.row_command(index, name)?;
                                        Ok(ChangeDecision::Accept)
                                    }),
                                )?;
                                item.automation_id(format!("Object {name}"));
                                Ok(())
                            })
                            .map_err(anyhow::Error::from)?;
                    }
                    Ok(())
                },
            )?;
            let folder = panel.clone();
            if branch {
                let svg = crate::chrome::icon(if folded {
                    "M9 5l7 7-7 7"
                } else {
                    "M5 9l7 7 7-7"
                });
                let caption = if folded { "Expand" } else { "Collapse" };
                node.disclosure.configure(
                    ctx,
                    &panel.theme,
                    ButtonProps {
                        label: "",
                        accessible_name: Some(caption),
                        leading_icon: Some(&svg),
                        size: ButtonSize::IconSm,
                        variant: ButtonVariant::Ghost,
                        ..Default::default()
                    },
                    ButtonEvents::new(move |_| {
                        if !folder.folded.borrow_mut().remove(&id) {
                            folder.folded.borrow_mut().insert(id);
                        }
                        folder.nodes()
                    }),
                )?;
                node.disclosure.automation_id(format!("{caption} {label}"));
            }
            node.disclosure.width(px(21.)).height(px(h)).flex_shrink(0.);
            let symbol = crate::chrome::symbol(if hidden {
                "Show selected"
            } else {
                "Hide selected"
            })
            .unwrap();
            let eye = panel.clone();
            let title = if selected {
                format!("{action} selected")
            } else {
                format!("{action} #{id}")
            };
            node.visibility.configure(
                ctx,
                &panel.theme,
                ButtonProps {
                    label: "",
                    accessible_name: Some(&title),
                    leading_icon: Some(&symbol),
                    size: ButtonSize::IconSm,
                    variant: ButtonVariant::Ghost,
                    ..Default::default()
                },
                ButtonEvents::new(move |_| eye.row_command(index, action)),
            )?;
            node.visibility
                .automation_id(title)
                .width(px(25.))
                .height(px(h))
                .flex_shrink(0.);
            node.trigger.configure(
                ctx,
                &menu,
                ContextMenuTriggerProps {
                    accessible_name: Some(&label),
                    ..Default::default()
                },
            )?;
            node.trigger
                .area_mut()
                .flex_grow(1.)
                .min_width(px(0.))
                .height(px(h))
                .clip_children(true);
            let btn = node.trigger.body_mut();
            let on = panel.clone();
            let symbol = crate::chrome::icon(crate::chrome::CUBE);
            btn.configure(
                ctx,
                &panel.theme,
                ButtonProps {
                    label: &label,
                    leading_icon: Some(&symbol),
                    size: ButtonSize::Sm,
                    variant: if active {
                        ButtonVariant::Secondary
                    } else {
                        ButtonVariant::Ghost
                    },
                    ..Default::default()
                },
                ButtonEvents::new(move |e| {
                    let mods =
                        if let gfx_ui::interaction::component_event::ActivationSource::Pointer {
                            modifiers,
                            ..
                        } = e.event.source
                        {
                            modifiers
                        } else {
                            Default::default()
                        };
                    on.choose(index, mods)
                }),
            )?;
            panel
                .tree_rows
                .borrow_mut()
                .push((btn.root.id(), Some(index)));
            let drag = panel.clone();
            btn.root.on_drag_ended(ctx, move |e| {
                if e.event.cancelled || !drag.transport.editing.get_val() {
                    return Ok(());
                }
                let rows = drag.tree_rows.borrow().clone();
                for (target, parent) in rows {
                    if parent == Some(index) {
                        continue;
                    }
                    let Some((x, y)) = e.global_pos(target) else {
                        continue;
                    };
                    let (w, h) = e.size(target)?;
                    if (x..x + w).contains(&e.event.x) && (y..y + h).contains(&e.event.y) {
                        let result = drag.studio.borrow_mut().reparent(index, parent);
                        if let Err(err) = result {
                            drag.status.set(err.to_string());
                            return Ok(());
                        }
                        return drag.rebuild();
                    }
                }
                Ok(())
            });

            btn.surface
                .justify_content(justify_flex_start())
                .pad_left(px(4.))
                .clip_children(true);
            if !shown {
                btn.surface.opacity(0.55);
            }
            btn.height(px(h)).width(pct(100.)).automation_id(label);
            Ok(())
        })?;
        Ok(())
    }
}

#[test]
fn visible_order_is_depth_first_and_folding_keeps_siblings() {
    let p = [None, None, Some(0), Some(2), Some(0)];
    let rows = flatten(&p, |_| false);
    assert_eq!(
        rows.iter().map(|r| r.index).collect::<Vec<_>>(),
        [0, 2, 3, 4, 1]
    );
    assert_eq!(rows[2].depth, 2);
    assert_eq!(
        flatten(&p, |i| i == 2)
            .iter()
            .map(|r| r.index)
            .collect::<Vec<_>>(),
        [0, 2, 4, 1]
    );
    let deep = (0usize..4096).map(|i| i.checked_sub(1)).collect::<Vec<_>>();
    assert_eq!(flatten(&deep, |_| false).last().unwrap().depth, 4095);
}
