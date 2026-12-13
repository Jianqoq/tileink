use super::*;

impl DamagePlan {
    pub(crate) fn apply_scroll(
        &mut self,
        delta: [i32; 2],
        size: (u32, u32),
        config: IncrementalRenderConfig,
    ) {
        // Never override invalidation, missing history, a resize or force-full.
        if !matches!(
            self.stats.full_redraw_reason,
            None | Some(FullRedrawReason::DirtyTileThreshold)
        ) {
            return;
        }
        let Some((region, exposed)) = scroll_region(delta, size) else {
            return;
        };
        let ratio = tile_ratio(&exposed);
        if ratio >= config.full_redraw_ratio || exposed.len() >= self.tiles.len() {
            return;
        }
        self.tiles = exposed;
        self.stats.scroll_reuse = Some(region);
        self.stats.full_redraw = false;
        self.stats.full_redraw_reason = None;
        self.stats.dirty_tiles = self.tiles.len();
        self.stats.dirty_ratio = ratio;
    }
}

// The GPU clears complete dirty tiles. Round the copied destination inward
// so the two paths partition the viewport, including its partial final tile.
fn axis(n: u32, d: i32) -> Option<(u32, u32, u32)> {
    let shift = d.unsigned_abs();
    if shift >= n {
        return None;
    }
    let (src, start, end) = if d < 0 {
        (shift, 0, (n - shift) / TILE_SIZE * TILE_SIZE)
    } else {
        let start = shift.div_ceil(TILE_SIZE) * TILE_SIZE;
        (start - shift, start, n)
    };
    (start < end).then_some((src, start, end))
}

fn scroll_region([dx, dy]: [i32; 2], (w, h): (u32, u32)) -> Option<(ScrollReuse, DamageTiles)> {
    if [dx, dy] == [0, 0] {
        return None;
    }
    let (sx, x0, x1) = axis(w, dx)?;
    let (sy, y0, y1) = axis(h, dy)?;
    let mut exposed = DamageTiles::new((w, h));
    let mut add = |l: u32, t: u32, r: u32, b: u32| {
        exposed.add_bounds(Bounds::new(l as i32, t as i32, r as i32, b as i32));
    };
    add(0, 0, x0, h);
    add(x1, 0, w, h);
    add(x0, 0, x1, y0);
    add(x0, y1, x1, h);
    Some((
        ScrollReuse {
            source: [sx, sy],
            destination: [x0, y0],
            extent: [x1 - x0, y1 - y0],
        },
        exposed,
    ))
}

#[cfg(test)]
#[test]
fn copied_and_exposed_pixels_partition_odd_sized_viewport() {
    let (w, h) = (TILE_SIZE * 5 + 3, TILE_SIZE * 3 + 1);
    for delta in [
        [0, 0],
        [w as i32, 0],
        [0, i32::MIN],
        [1 - h as i32, -(h as i32) + 1],
    ] {
        assert!(scroll_region(delta, (w, h)).is_none());
    }
    for [dx, dy] in [
        [1, 0],
        [-1, 1],
        [0, -1],
        [7, -11],
        [-9, -7],
        [TILE_SIZE as i32, 0],
    ] {
        let (r, tiles) = scroll_region([dx, dy], (w, h)).unwrap();
        let [x, y] = r.destination;
        assert_eq!(r.source, [(x as i32 - dx) as u32, (y as i32 - dy) as u32]);
        assert!(r.source[0] + r.extent[0] <= w && r.source[1] + r.extent[1] <= h);
        for j in 0..h {
            for i in 0..w {
                let copied = (x..x + r.extent[0]).contains(&i) && (y..y + r.extent[1]).contains(&j);
                let dirty = tiles
                    .list()
                    .contains(&(j / TILE_SIZE * w.div_ceil(TILE_SIZE) + i / TILE_SIZE));
                assert_ne!(copied, dirty);
            }
        }
    }
}
