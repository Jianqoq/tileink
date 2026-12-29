#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hybrid_optical_work_preserves_both_queues_and_fits_the_clear_dispatch() {
        for size in [
            [1, 1],
            [2, 7],
            [4, 4],
            [17, 1],
            [111, 75],
            [1920, 1080],
            [4096, 2160],
        ] {
            let n = size[0] * size[1];
            let mandatory = 16 + n * 8 + SENSOR_BYTES;
            assert_eq!(work_layout(size, false, u32::MAX).unwrap(), (mandatory, 0));
            assert!(work_layout(size, true, mandatory - 1).is_err());
            for room in [0, 79, 80, 480, 1 << 27] {
                let limit = mandatory + room;
                let (bytes, slots) = work_layout(size, true, limit).unwrap();
                assert!(slots == 0 || slots.is_power_of_two());
                assert_eq!(slots > 0, room >= 80 && n >= 16);
                assert!(5 * slots <= n && slots <= 1 << 17);
                assert_eq!(bytes, mandatory + slots * 80);
                assert!(bytes <= limit);
            }
        }
        assert!(work_layout([u32::MAX, 2], true, u32::MAX).is_err());
    }

    #[test]
    fn hybrid_cascade_storage_is_bounded_and_cleared_in_full_rows() {
        let mut c = Cascades {
            levels: 6,
            spacing: 0.1,
            directions: 3,
            capacity: 64,
        };
        let mut expected = 0;
        for i in 0..6 {
            let k = 4u32.pow(i);
            expected += (64 / k).max(1) * (16 + 32 * 3 * k);
        }
        let n = layout(c, u32::MAX).unwrap();
        assert_eq!(n, expected.next_multiple_of(4096));
        assert!(layout(c, n - 1).is_err());
        c.capacity = 1 << 20;
        c.directions = 64;
        assert!(layout(c, u32::MAX).is_err());
    }
}
