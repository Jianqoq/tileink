use super::{Adaptive, SamplingError};

/// Binary subdivision gives each subtree its proportional share, clamped
/// to what both children can actually consume.
///
/// Every split conserves the
/// integer parent count. A zero weight denotes an inactive edge lane.
/// # Errors
/// Requires valid limits and finite non-negative priorities.
pub fn allocate_tile(b: Adaptive, scores: &[f32; 64]) -> Result<[u32; 64], SamplingError> {
    b.validate()?;
    if scores.iter().any(|&v| v < 0. || !v.is_finite()) {
        return Err(SamplingError("invalid priority"));
    }
    let mut tree = [(0_f32, 0_u32); 128];
    for (item, &v) in tree[64..].iter_mut().zip(scores) {
        *item = (v, u32::from(v > 0.));
    }
    for i in (1..64).rev() {
        let (a, m) = tree[2 * i];
        let (c, n) = tree[2 * i + 1];
        tree[i] = (a + c, m + n);
    }
    if !tree[1].0.is_finite() {
        return Err(SamplingError("priority overflow"));
    }
    let mut counts = [0; 128];
    counts[1] = b.target * tree[1].1;
    for i in 1..64 {
        let (left, m) = tree[2 * i];
        let n = tree[2 * i + 1].1;
        let total = counts[i];
        if total == 0 {
            continue;
        }
        let low = (m * b.min).max(total.saturating_sub(n * b.max));
        let high = (m * b.max).min(total - n * b.min);
        let desired = if left == tree[2 * i + 1].0 {
            total.div_ceil(2)
        } else {
            (total as f32 * (left / tree[i].0) + 0.5) as u32
        };
        let split = desired.clamp(low, high);
        counts[2 * i] = split;
        counts[2 * i + 1] = total - split;
    }
    Ok(std::array::from_fn(|i| counts[i + 64]))
}
