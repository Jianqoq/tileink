//! File-backed assets live apart from instances. Selecting a row locates an
//! existing instance. Its plus button always places the entire source model.
mod palette;
use crate::panel::Panel;
use anyhow::Result;
use gfx_ui::{
    build::Widget,
    elements::{CanvasScene, CanvasView, DynChildren, Rect, Text},
    layout::StyleExt,
    macros::component,
    prelude::*,
    var::State,
};
use gfx_ui_shadcn::{
    button::{Button, ButtonEvents, ButtonProps, ButtonSize, ButtonVariant},
    theme::FONT_FAMILY,
};

#[component(hierarchy:row {picture caption {locate place}})]
struct AssetRow {
    #[child]
    row: Rect,
    #[child]
    picture: CanvasView,
    #[child]
    caption: Rect,
    #[child]
    locate: Button,
    #[child]
    place: Button,
}
#[component(hierarchy:row {swatch detail {name kind} action})]
struct MaterialRow {
    #[child]
    row: Rect,
    #[child]
    swatch: Rect,
    #[child]
    detail: Rect,
    #[child]
    name: Text,
    #[child]
    kind: Text,
    #[child]
    action: Button,
}

impl Panel {
    pub fn assets(&self) -> Result<()> {
        self.hosted().assets_here()
    }
    fn assets_here(&self) -> Result<()> {
        let rows = &self.assets;
        rows.clear()?;
        if self.shader_board()? || self.asset_tabs()? {
            return Ok(());
        }
        let s = self.studio.borrow();
        let (_, tris) = s.asset_stats(s.entity_asset(s.selected));
        self.caption(
            &self.asset_tabs,
            State::new(format!(
                "   {} {}    ·    {tris} tris",
                s.asset_count(),
                if s.asset_count() == 1 {
                    "model"
                } else {
                    "models"
                }
            )),
        )?;
        let pages = s.asset_count().div_ceil(12);
        let page = self.asset_page.get().min(pages - 1);
        let caption = format!("Page {}   /   {}", page + 1, pages);
        if pages > 1 {
            self.button(
                &self.asset_tabs,
                format!("{caption}     Next page"),
                false,
                move |p| {
                    p.asset_page.set((page + 1) % pages);
                    p.assets()
                },
            )?;
        }
        self.card_grid(move |p, g| p.asset_cards(g, page))
    }
    pub(crate) fn card_grid(
        &self,
        build: impl Fn(&Self, &gfx_ui::elements::DynChildrenHandle) -> Result<()> + 'static,
    ) -> Result<()> {
        let panel = self.clone();
        self.assets.push_with::<DynChildren, _>(move |grid, _| {
            grid.flex_direction(flex_row())
                .flex_wrap(gfx_ui::lib::taffy::FlexWrap::Wrap)
                .gap(px(9.))
                .width(pct(100.));
            build(&panel, &grid.handle())?;
            Ok(())
        })?;
        Ok(())
    }
    fn asset_cards(&self, rows: &gfx_ui::elements::DynChildrenHandle, page: usize) -> Result<()> {
        let s = self.studio.borrow();
        let selected = s.entity_asset(s.selected);
        for id in (0..s.asset_count()).skip(page * 12).take(12) {
            let name = s.asset_name(id).to_owned();
            let label = shorten(&name, 16);
            let geometry = s.model.nodes[s.asset_nodes(id)]
                .iter()
                .any(|n| !n.primitives.is_empty());
            let on = self.clone();
            let active = selected == id;
            rows.push_with::<AssetRow, _>(move |row, ctx| {
                let theme = on.theme.tokens.get_val();
                row.row
                    .flex_direction(flex_column())
                    .align_items(align_center())
                    .gap(px(3.))
                    .pad(px(4.))
                    .width(px(166.))
                    .height(px(120.))
                    .flex_shrink(0.)
                    .color(if active { theme.secondary } else { theme.card });
                row.caption
                    .flex_direction(flex_row())
                    .align_items(align_center())
                    .width(pct(100.))
                    .height(px(26.))
                    .flex_shrink(0.);
                row.picture.width(px(82.)).height(px(82.)).flex_shrink(0.);
                let icon = crate::chrome::icon("M4 3h11l5 5v13H4zM14 3v6h6M8 13h8m-8 4h5");
                if geometry {
                    let studio = on.studio.clone();
                    let gpu = std::rc::Rc::new(std::cell::RefCell::new(None));
                    row.picture
                        .automation_id(format!("Thumbnail {name}"))
                        .scene(CanvasScene::new(move |canvas, m| {
                            let studio = studio.clone();
                            let gpu = gpu.clone();
                            let size = (m.width * m.scale_factor).round().max(1.) as u32;
                            canvas.push_viewport(
                                gfx_ui::lib::peniko::kurbo::Rect::new(
                                    0.,
                                    0.,
                                    m.width as f64,
                                    m.height as f64,
                                ),
                                (size, size),
                                tileink::PatternSampling::Bilinear,
                                move |ctx| {
                                    studio.borrow_mut().thumbnail(
                                        ctx,
                                        id,
                                        size,
                                        &mut gpu.borrow_mut(),
                                    )
                                },
                            );
                            Ok(())
                        }));
                }
                let locate = on.clone();
                row.locate.configure(
                    ctx,
                    &on.theme,
                    ButtonProps {
                        label: &label,
                        leading_icon: (!geometry).then_some(icon.as_str()),
                        size: ButtonSize::Sm,
                        variant: if active {
                            ButtonVariant::Secondary
                        } else {
                            ButtonVariant::Ghost
                        },
                        ..Default::default()
                    },
                    ButtonEvents::new(move |_| {
                        let found = {
                            let state = locate.studio.borrow();
                            (0..state.scene.len()).find(|&i| state.entity_asset(i) == id)
                        };
                        if let Some(i) = found {
                            locate.select(i)?;
                        } else {
                            locate.status.set("Use + to place this asset".to_owned());
                        }
                        Ok(())
                    }),
                )?;
                row.locate
                    .flex_grow(1.)
                    .min_width(px(0.))
                    .automation_id(format!("Locate {name}"));
                row.locate
                    .surface
                    .justify_content(justify_flex_start())
                    .clip_children(true);
                let place = on.clone();
                let add = crate::chrome::icon("M4 12h16M12 4v16");
                let title = format!("Place {name}");
                row.place.configure(
                    ctx,
                    &on.theme,
                    ButtonProps {
                        label: "",
                        accessible_name: Some(&title),
                        leading_icon: Some(&add),
                        size: ButtonSize::IconSm,
                        variant: ButtonVariant::Ghost,
                        ..Default::default()
                    },
                    ButtonEvents::new(move |_| {
                        let result = place.studio.borrow_mut().place_asset(id);
                        if let Err(e) = result {
                            place.status.set(e.to_string());
                            return Ok(());
                        }
                        place.rebuild()
                    }),
                )?;
                row.place.automation_id(title);
                Ok(())
            })?;
        }
        Ok(())
    }
    pub fn material_card(&self, s: &tileink_runtime::studio::Studio) -> Result<()> {
        let Some(mid) = s.material() else {
            return Ok(());
        };
        let panel = self.clone();
        let name = shorten(&s.model.material_names[mid], 22);
        let users = s.material_users(mid);
        let [r, g, b, _] = crate::interface::colors::swatch_bytes(s.model.materials[mid].color);
        self.section("Mesh material")?;
        self.inspector
            .push_with::<MaterialRow, _>(move |row, ctx| {
                let t = panel.theme.tokens.get_val();
                row.row
                    .flex_direction(flex_row())
                    .color(t.card)
                    .pad(px(9.))
                    .align_items(align_center())
                    .gap(px(11.));
                row.swatch
                    .width(px(32.))
                    .height(px(32.))
                    .color(gfx_ui::Color::rgb(r, g, b));
                row.detail
                    .flex_direction(flex_column())
                    .flex_grow(1.)
                    .min_width(px(0.))
                    .clip_children(true);
                row.name
                    .text(name)
                    .family(FONT_FAMILY)
                    .font_size(13.)
                    .line_height(18.)
                    .color(t.foreground);
                let label = if users > 1 {
                    format!("PBR   ·   Shared by {users}")
                } else {
                    "PBR   ·   1 entity".to_owned()
                };
                row.kind
                    .text(label)
                    .family(FONT_FAMILY)
                    .font_size(11.)
                    .line_height(16.)
                    .color(t.muted_foreground);
                let edit = panel.clone();
                row.action.configure(
                    ctx,
                    &panel.theme,
                    ButtonProps {
                        label: "Edit",
                        size: ButtonSize::Sm,
                        variant: ButtonVariant::Ghost,
                        ..Default::default()
                    },
                    ButtonEvents::new(move |_| {
                        edit.tab.set(0);
                        edit.inspector_tabs()?;
                        edit.inspect()
                    }),
                )?;
                Ok(())
            })?;
        Ok(())
    }
}
pub(crate) fn shorten(value: &str, n: usize) -> String {
    if value.chars().count() <= n {
        return value.into();
    }
    format!("{}…", value.chars().take(n - 1).collect::<String>())
}
