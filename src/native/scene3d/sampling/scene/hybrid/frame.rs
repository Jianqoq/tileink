#[cfg(test)]
mod tests {
    use super::{SurfaceLayout, fits_compact};

    #[test]
    fn hybrid_surface_layout_never_truncates_or_aliases_planes() {
        use SurfaceLayout::*;
        assert_eq!(SurfaceLayout::select(16384, 1024, true), Constant);
        assert_eq!(SurfaceLayout::select(16384, 1024, false), Tagged);
        assert_eq!(SurfaceLayout::select(16385, 32, true), Full);
        assert_eq!(SurfaceLayout::select(41, 1025, false), Full);
        for h in 1..=17 {
            let [width, height] = Tagged.extent([7, h]);
            assert_eq!(width, 21);
            assert!(height <= 2 * h);
            let mut occupied = std::collections::HashSet::new();
            for plane in 0u32..5 {
                for y in 0..h {
                    let row = y + plane.saturating_sub(3) * h;
                    let (tile, line) = if plane < 3 {
                        (plane, y)
                    } else {
                        (row % 3, h + row / 3)
                    };
                    assert!((tile + 1) * 7 <= width && line < height);
                    assert!(occupied.insert((tile, line)));
                }
            }
        }
    }

    #[test]
    fn hybrid_surface_tag_requires_lossless_ids() {
        assert!(fits_compact(16384, 1024));
        assert!(!fits_compact(16385, 1));
        assert!(!fits_compact(1, 1025));
        assert!(!fits_compact(1, 0));
    }
}
