//! Proxy for deterioration of a refitted BLAS. The hardware tree is opaque.
//! Keep the *original* spatial partition of the landmarks, even for very slow
//! motion. Only an actual full build establishes a different partition.
use glam::Vec3;

pub(super) const SAMPLES: usize = 128;
const LEAF: usize = 4;

pub(super) struct Quality {
    order: [u8; SAMPLES],
    cost: f64,
}

fn bounds(points: &[Vec3], indices: &[u8]) -> Vec3 {
    let mut lo = Vec3::splat(f32::INFINITY);
    let mut hi = -lo;
    for &i in indices {
        let p = points[usize::from(i)];
        lo = lo.min(p);
        hi = hi.max(p);
    }
    hi - lo
}

fn partition(points: &[Vec3], indices: &mut [u8]) {
    if indices.len() <= LEAF {
        return;
    }
    let size = bounds(points, indices);
    let axis = size.max_position();
    let mid = indices.len() / 2;
    indices.select_nth_unstable_by(mid, |&i, &j| {
        points[usize::from(i)][axis].total_cmp(&points[usize::from(j)][axis])
    });
    let (a, b) = indices.split_at_mut(mid);
    partition(points, a);
    partition(points, b);
}

fn area(size: Vec3) -> f64 {
    let [x, y, z] = size.as_dvec3().to_array();
    x * y + x * z + y * z
}

// SAH with constant node and primitive cost. Normalization removes translation
// and uniform scale. Do not treat a collapsed or invalid sample as stable.
fn cost(points: &[Vec3], indices: &[u8]) -> Option<f64> {
    if points.len() != SAMPLES || points.iter().any(|p| !p.is_finite()) {
        return None;
    }
    let root = area(bounds(points, indices));
    let mut total = 0.0;
    let mut size = LEAF;
    while size < SAMPLES {
        let weight = if size == LEAF { LEAF as f64 } else { 1.0 };
        for chunk in indices.chunks_exact(size) {
            total += weight * area(bounds(points, chunk));
        }
        size *= 2;
    }
    let result = total / root;
    (result.is_finite() && result > 0.0).then_some(result)
}

impl Quality {
    pub(super) fn build(points: &[Vec3]) -> Option<Self> {
        if points.len() != SAMPLES {
            return None;
        }
        let mut order = std::array::from_fn(|i| i as u8);
        partition(points, &mut order);
        let cost = cost(points, &order)?;
        Some(Self { order, cost })
    }

    pub(super) fn ratio(&self, points: &[Vec3]) -> Option<f64> {
        // Compare both partitions on *the same current shape*. Comparing
        // against the original cost hides separation when the entire root
        // box grows, and can penalize a shape no rebuild could improve.
        let current = cost(points, &self.order)?;
        let fresh = Self::build(points)?;
        Some(current / fresh.cost)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid() -> Vec<Vec3> {
        (0..SAMPLES)
            .map(|i| Vec3::new((i % 8) as f32, (i / 8 % 8) as f32, (i / 64) as f32))
            .collect()
    }

    #[test]
    fn deformation_quality_tracks_cumulative_local_distortion() {
        let p = grid();
        let q = Quality::build(&p).unwrap();
        let transform = p
            .iter()
            .map(|x| *x * 3. + Vec3::splat(128.))
            .collect::<Vec<_>>();
        assert_eq!(q.ratio(&transform), Some(1.));
        let mut steps = p.clone();
        for i in 1..=300 {
            for (j, x) in steps.iter_mut().enumerate() {
                x.z += if j % 2 == 0 { 0.01 } else { -0.01 };
            }
            if i == 1 {
                assert!(q.ratio(&steps).unwrap() < 1.05);
            }
        }
        assert!(q.ratio(&steps).unwrap() > super::super::MAX_COST_RATIO);
        assert_eq!(Quality::build(&steps).unwrap().ratio(&steps), Some(1.0));
        steps[11] = Vec3::NAN;
        assert!(q.ratio(&steps).is_none());
        assert!(Quality::build(&[Vec3::ZERO; SAMPLES]).is_none());
    }
}
