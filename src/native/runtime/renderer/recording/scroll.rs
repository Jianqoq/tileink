//! Upload only paint and geometry touching the exposed strips. Keep this
//! transient, densely indexed scene separate from persistent arena offsets.
use super::{Canvas, SceneCache};
use crate::{
    ScrollReuse,
    shared::execution::{Command, ROOT_COMMAND_LIST_ID},
};

pub(super) struct ScrollScene {
    canvas: Canvas,
    cache: SceneCache,
}

impl ScrollScene {
    pub(super) fn new(source: &Canvas) -> Self {
        Self {
            canvas: Canvas::with_surface(source.surface()),
            cache: SceneCache::default(),
        }
    }

    pub(super) fn prepare<'a>(
        &'a mut self,
        source: &'a Canvas,
        region: ScrollReuse,
    ) -> (&'a mut SceneCache, &'a Canvas) {
        self.canvas.reset_to_surface(source.surface());
        let [x, y] = region.destination;
        let (w, h) = source.physical_size();
        let right = (x + region.extent[0]) as i32;
        let bottom = (y + region.extent[1]) as i32;
        let out = &mut self.canvas;
        // The scroll eligibility check accepts only flat draw lists under
        // scene leaves. Follow the materialized lists, not arena allocation order.
        for leaf in &source.command_lists[ROOT_COMMAND_LIST_ID].commands {
            let Command::MaterializedRetainedScene { fragment, .. } = leaf else {
                return (&mut self.cache, source);
            };
            for command in &source.command_lists[fragment.start].commands {
                let Command::Draw(i) = *command else {
                    return (&mut self.cache, source);
                };
                let mut draw = source.draw_records[i];
                let b = draw.pixel_bounds;
                if b.x1 <= 0
                    || b.y1 <= 0
                    || b.x0 >= w as i32
                    || b.y0 >= h as i32
                    || (b.x0.max(0) >= x as i32
                        && b.y0.max(0) >= y as i32
                        && b.x1.min(w as i32) <= right
                        && b.y1.min(h as i32) <= bottom)
                {
                    continue;
                }
                draw.sdf_offset = append(
                    &mut out.sdf_blob,
                    &source.sdf_blob,
                    draw.sdf_offset,
                    draw.sdf_len,
                );
                draw.brush_offset = append(
                    &mut out.brush_blob,
                    &source.brush_blob,
                    draw.brush_offset,
                    draw.brush_len,
                );
                let index = out.draw_records.len();
                out.draw_records.push(draw);
                out.command_lists[ROOT_COMMAND_LIST_ID]
                    .commands
                    .push(Command::Draw(index));
            }
        }
        (&mut self.cache, &self.canvas)
    }
}

fn append(dest: &mut Vec<u32>, source: &[u32], offset: u32, len: u32) -> u32 {
    let new_offset = dest.len() as u32;
    let start = offset as usize;
    dest.extend_from_slice(&source[start..start + len as usize]);
    new_offset
}
