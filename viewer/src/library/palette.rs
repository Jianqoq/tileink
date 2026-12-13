//! Material slots are shared across the model, assignments are per instance.
//! A click applies to the selection, a drag can target a different mesh.
use super::*;
use tileink_runtime::editor::Batch;
#[component(hierarchy:row {chip label})]
struct Slot {
    #[child]
    row: Rect,
    #[child]
    chip: Rect,
    #[child]
    label: Button,
}

impl Panel {
    pub(crate) fn material_palette(&self) -> Result<()> {
        let s = self.studio.borrow();
        let count = s.model.materials.len();
        let pages = count.div_ceil(12);
        let page = self
            .browser
            .material_page
            .get()
            .min(pages.saturating_sub(1));
        if pages > 1 {
            self.button(
                &self.asset_tabs,
                format!("Page {} / {pages}    Next", page + 1),
                false,
                move |p| {
                    p.browser.material_page.set((page + 1) % pages);
                    p.assets()
                },
            )?;
        }
        self.card_grid(move |panel, grid| {
            let s = panel.studio.borrow();
            for index in (0..s.model.materials.len()).skip(12 * page).take(12) {
                let p = panel.clone();
                let [r, g, b, _] =
                    crate::interface::colors::swatch_bytes(s.model.materials[index].color);
                let name = shorten(&s.model.material_names[index], 19);
                let active = s.material() == Some(index);
                grid.push_with::<Slot, _>(move |slot, ctx| {
                    slot.row
                        .flex_direction(flex_row())
                        .align_items(align_center())
                        .gap(px(6.))
                        .width(px(180.))
                        .height(px(48.))
                        .pad(px(5.))
                        .color(p.theme.tokens.get_val().card);
                    slot.chip
                        .width(px(36.))
                        .height(px(36.))
                        .flex_shrink(0.)
                        .color(gfx_ui::Color::rgb(r, g, b));
                    let on = p.clone();
                    slot.label.configure(
                        ctx,
                        &p.theme,
                        ButtonProps {
                            label: &name,
                            size: ButtonSize::Sm,
                            variant: if active {
                                ButtonVariant::Secondary
                            } else {
                                ButtonVariant::Ghost
                            },
                            ..Default::default()
                        },
                        ButtonEvents::new(move |_| on.batch_edit(Batch::Material(Some(index)))),
                    )?;
                    slot.label
                        .automation_id(format!("Material slot {index}"))
                        .flex_grow(1.)
                        .min_width(px(0.));
                    slot.label
                        .surface
                        .justify_content(justify_flex_start())
                        .clip_children(true);
                    for control in [&mut *slot.chip, &mut *slot.label.root] {
                        let drag = p.clone();
                        control.on_drag_ended(ctx, move |e| {
                            if e.event.cancelled || !drag.transport.editing.get_val() {
                                return Ok(());
                            }
                            let mut targets = drag.tree_rows.borrow().clone();
                            targets.push((drag.browser.view, None));
                            for (target, mesh) in targets {
                                if mesh.is_none() && target != drag.browser.view {
                                    continue;
                                }
                                let Some((x, y)) = e.global_pos(target) else {
                                    continue;
                                };
                                let (w, h) = e.size(target)?;
                                let uv = glam::Vec2::new((e.event.x - x) / w, (e.event.y - y) / h);
                                if !(uv.cmpge(glam::Vec2::ZERO) & uv.cmplt(glam::Vec2::ONE)).all() {
                                    continue;
                                }
                                let hit = mesh.or_else(|| drag.studio.borrow_mut().pick(uv));
                                if let Some(id) = hit {
                                    if !drag.selection.borrow().contains(&id) {
                                        drag.select(id)?;
                                    }
                                    return drag.batch_edit(Batch::Material(Some(index)));
                                }
                            }
                            Ok(())
                        });
                    }
                    Ok(())
                })?;
            }
            Ok(())
        })?;
        if count == 0 {
            self.caption(
                &self.assets,
                State::new("No materials in this scene".into()),
            )?;
        } else {
            self.button(&self.asset_tabs, "Restore asset material", false, |p| {
                p.batch_edit(Batch::Material(None))
            })?;
        }
        Ok(())
    }
}
