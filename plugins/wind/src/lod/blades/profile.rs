//! Fit a folded, tapered surface, keeping both ends and each longitudinal
//! rail. A common parameterization lets us bound displacement at every
//! point on the triangles, including the old and new diagonals.
use super::Vec3;

#[derive(Default)]
struct Area {
    vector: Vec3,
    total: f32,
}

struct Grid {
    width: usize,
    points: Vec<Vec3>,
}

impl Grid {
    fn row(&self, i: usize) -> &[Vec3] {
        &self.points[i * self.width..(i + 1) * self.width]
    }

    fn area(&self) -> Area {
        let mut a = Area::default();
        for i in 1..self.points.len() / self.width {
            let (u, v) = (self.row(i - 1), self.row(i));
            for j in 0..self.width - 1 {
                let edge = u[j + 1] - v[j];
                for n in [(v[j] - u[j]).cross(edge), (v[j + 1] - v[j]).cross(edge)] {
                    a.vector += n;
                    a.total += n.length();
                }
            }
        }
        a
    }

    fn balance(&mut self, target: &Area) -> Option<()> {
        let fit = self.area();
        let projection = fit.vector.dot(target.vector);
        if projection <= 0. || !projection.is_finite() || fit.total <= 0. || !fit.total.is_finite()
        {
            return None;
        }
        // Match both the actual area and projection along the average
        // normal. Scale only across the blade; leave the midrib in place.
        let ratio = 0.5 * (target.total / fit.total + target.vector.length_squared() / projection);
        if !(ratio > 0. && ratio.is_finite()) {
            return None;
        }
        let w = self.width;
        for row in self.points.chunks_exact_mut(w) {
            let center = (row[(w - 1) / 2] + row[w / 2]) * 0.5;
            for p in row {
                *p = center + (*p - center) * ratio;
            }
        }
        let a = self.area();
        ((a.total - target.total).abs() <= 0.035 * target.total
            && a.vector.distance(target.vector) <= 0.055 * target.total)
            .then_some(())
    }
}

pub(super) struct Profile {
    original: Grid,
    arc: Vec<f32>,
    area: Area,
}

pub(super) struct Fit {
    pub(super) samples: Vec<(usize, Vec3)>,
    pub(super) error: f32,
}

impl Profile {
    pub(super) fn new(width: usize, points: &[Vec3]) -> Option<Self> {
        let last = points.len() - 1;
        let mut grid = vec![points[0]; width];
        grid.extend_from_slice(&points[1..last]);
        grid.extend(std::iter::repeat_n(points[last], width));
        let original = Grid {
            width,
            points: grid,
        };
        let area = original.area();
        if !area.total.is_finite() || area.total <= 0. || area.vector.length() < 0.73 * area.total {
            return None;
        }
        let mut arc = vec![0.];
        let mut distance = 0.;
        let center = |i: usize| {
            let row = original.row(i);
            (row[(width - 1) / 2] + row[width / 2]) * 0.5
        };
        for i in 1..original.points.len() / width {
            distance += center(i - 1).distance(center(i));
            if distance <= arc[i - 1] || !distance.is_finite() {
                return None;
            }
            arc.push(distance);
        }
        Some(Self {
            original,
            arc,
            area,
        })
    }

    // Piecewise linear least squares has a tridiagonal normal matrix.
    // Eliminate the endpoints and share the factorization across rails.
    fn solve(&self, knots: &[usize]) -> Option<Grid> {
        let w = self.original.width;
        let last = knots.len() - 1;
        let mut diagonal = vec![0.; last + 1];
        let mut cross = vec![0.; last + 1];
        let mut points = vec![Vec3::ZERO; (last + 1) * w];
        points[..w].copy_from_slice(self.original.row(0));
        points[last * w..].copy_from_slice(self.original.row(knots[last]));
        for (i, segment) in knots.windows(2).enumerate() {
            let (lo, hi) = (segment[0], segment[1]);
            for j in lo..hi {
                let t = (self.arc[j] - self.arc[lo]) / (self.arc[hi] - self.arc[lo]);
                let u = 1. - t;
                let weight = self.arc[j + 1] - self.arc[j.saturating_sub(1)];
                diagonal[i] += weight * u * u;
                diagonal[i + 1] += weight * t * t;
                cross[i] += weight * u * t;
                for (x, &p) in self.original.row(j).iter().enumerate() {
                    if i > 0 {
                        points[i * w + x] += p * (weight * u);
                    }
                    if i + 1 < last {
                        points[(i + 1) * w + x] += p * (weight * t);
                    }
                }
            }
        }
        for j in 0..w {
            let a = points[j] * cross[0];
            let b = points[last * w + j] * cross[last - 1];
            points[w + j] -= a;
            points[(last - 1) * w + j] -= b;
        }
        for i in 1..last {
            if i > 1 {
                let q = cross[i - 1] / diagonal[i - 1];
                diagonal[i] -= q * cross[i - 1];
                for j in i * w..(i + 1) * w {
                    let prev = points[j - w] * q;
                    points[j] -= prev;
                }
            }
            if diagonal[i] <= 0. || !diagonal[i].is_finite() {
                return None;
            }
        }
        for i in (1..last).rev() {
            for j in i * w..(i + 1) * w {
                if i + 1 < last {
                    let next = points[j + w] * cross[i];
                    points[j] -= next;
                }
                points[j] /= diagonal[i];
            }
        }
        Some(Grid { width: w, points })
    }

    fn deviation(&self, fit: &Grid, knots: &[usize]) -> f32 {
        let mut peak = 0f32;
        for (i, pair) in knots.windows(2).enumerate() {
            let (lo, hi) = (pair[0], pair[1]);
            let (a, b) = (fit.row(i), fit.row(i + 1));
            let mut prev = 0.;
            for j in lo..=hi {
                let t = (self.arc[j] - self.arc[lo]) / (self.arc[hi] - self.arc[lo]);
                let row = self.original.row(j);
                for x in 0..row.len() {
                    peak = peak.max(a[x].lerp(b[x], t).distance_squared(row[x]));
                    if x + 1 < row.len() {
                        let diagonal = |s| a[x + 1].lerp(b[x], s);
                        peak = peak.max(diagonal(t).distance_squared(row[x + 1].lerp(row[x], t)));
                        if j > lo + 1 && j < hi {
                            let s = prev / (1. + prev - t);
                            let old = self.original.row(j - 1)[x + 1].lerp(row[x], s);
                            peak = peak.max(diagonal(s).distance_squared(old));
                        }
                    }
                }
                prev = t;
            }
        }
        peak.sqrt()
    }

    pub(super) fn fit(&self, rows: usize) -> Option<Fit> {
        let end = self.arc.len() - 1;
        if rows + 1 >= end {
            return None;
        }
        let mut knots = vec![0];
        for i in 1..=rows {
            let t = self.arc[end] * (i as f32 / (rows + 1) as f32);
            let j = self.arc.partition_point(|&d| d < t);
            knots.push(j.clamp(knots[i - 1] + 1, end - 1 - (rows - i)));
        }
        knots.push(end);
        let mut grid = self.solve(&knots)?;
        grid.balance(&self.area)?;
        let w = grid.width;
        let mut samples = Vec::with_capacity(2 + rows * w);
        samples.push((0, grid.row(0)[0]));
        for (i, &row) in knots.iter().enumerate().take(rows + 1).skip(1) {
            for (j, &p) in grid.row(i).iter().enumerate() {
                samples.push((1 + (row - 1) * w + j, p));
            }
        }
        samples.push((1 + (end - 1) * w, grid.row(rows + 1)[0]));
        Some(Fit {
            samples,
            error: self.deviation(&grid, &knots),
        })
    }
}

#[test]
fn deviation_includes_crossings_inside_the_old_triangles() {
    // One interval of a folded strip. At the rails the largest height
    // error is 1/3. At the old cross-sections it is 4/9. The two
    // diagonals intersect at the center, where it reaches 1/2.
    let row = |y, a, b| [Vec3::new(0., y, a), Vec3::new(1., y, b)];
    let start = row(0., 0., 0.);
    let end = row(1., 0., 1.);
    let original = Grid {
        width: 2,
        points: [
            start,
            row(1. / 3., 0., 2. / 3.),
            row(2. / 3., 1. / 3., 2. / 3.),
            end,
        ]
        .concat(),
    };
    let profile = Profile {
        area: original.area(),
        original,
        arc: vec![0., 1., 2., 3.],
    };
    let fit = Grid {
        width: 2,
        points: [start, end].concat(),
    };
    assert!((profile.deviation(&fit, &[0, 3]) - 0.5).abs() < 1e-6);
}
