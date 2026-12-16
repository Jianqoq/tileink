//! Equal-mass slicing (Ahmed et al., Z++, algorithms 1 and 2). A summed
//! area table is bilinearly interpolated at *continuous* box boundaries.
//! The resulting proposal is constant inside each rectangle. Evaluation
//! returns its actual density even when the source weights vary inside it.
use super::{Area, AreaPdf, Draw, SamplingError, shape, valid};
use crate::scene3d::sampling::sequence::sobol_pair;

struct Integral {
    data: Vec<f64>,
    size: [usize; 2],
}
impl Integral {
    fn new(size: [usize; 2], weights: &[f32]) -> Self {
        let [w, h] = size;
        let mut data = vec![0.; (w + 1) * (h + 1)];
        for (y, row) in weights.chunks_exact(w).enumerate() {
            let mut sum = 0.;
            for (x, &v) in row.iter().enumerate() {
                sum += f64::from(v);
                let k = y * (w + 1) + x + 1;
                data[k + w + 1] = sum + data[k];
            }
        }
        Self { data, size }
    }
    fn at(&self, x: f32, y: f32) -> f64 {
        let [w, h] = self.size;
        let xx = f64::from(x) * w as f64;
        let yy = f64::from(y) * h as f64;
        let i = (xx as usize).min(w - 1);
        let j = (yy as usize).min(h - 1);
        let t = xx - i as f64;
        let s = yy - j as f64;
        let row = |y| {
            let k: usize = y * (w + 1) + i;
            self.data[k] * (1. - t) + self.data[k + 1] * t
        };
        row(j) * (1. - s) + row(j + 1) * s
    }
    fn mass(&self, [l, t, r, b]: [f32; 4]) -> f64 {
        self.at(r, b) - self.at(l, b) - self.at(r, t) + self.at(l, t)
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Cut {
    axis: usize,
    split: f32,
}
#[derive(Clone, Debug)]
pub struct Slices {
    depth: u32,
    boxes: Vec<[f32; 4]>,
    cuts: Vec<Cut>,
}
impl Slices {
    /// # Errors
    /// Requires a valid importance map. At most 16 high bits may select
    /// rectangles, leaving at least 16 bits for the interior Sobol net.
    pub fn new(size: [usize; 2], weights: &[f32], depth: u32) -> Result<Self, SamplingError> {
        shape(size, weights)?;
        if depth > 16 {
            return Err(SamplingError("slice depth exceeds 16"));
        }
        let n = 1usize << depth;
        let mut result = Self {
            depth,
            boxes: vec![[0.; 4]; n],
            cuts: vec![Cut::default(); n],
        };
        result.split(&Integral::new(size, weights), 1, [0., 0., 1., 1.])?;
        Ok(result)
    }
    fn split(&mut self, sat: &Integral, id: usize, r: [f32; 4]) -> Result<(), SamplingError> {
        let n = self.boxes.len();
        if id >= n {
            if !self.density(r).value().is_finite() {
                return Err(SamplingError("invalid slice density"));
            }
            self.boxes[id - n] = r;
            return Ok(());
        }
        let axis =
            usize::from((r[2] - r[0]) * (sat.size[0] as f32) <= (r[3] - r[1]) * sat.size[1] as f32);
        let half = sat.mass(r) * 0.5;
        let (mut lo, mut hi) = (r[axis], r[axis + 2]);
        let (mut a, mut b) = (r, r);
        for _ in 0..48 {
            let mid = f32::midpoint(lo, hi);
            if mid == lo || mid == hi {
                break;
            }
            a[axis + 2] = mid;
            if sat.mass(a) < half {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let split = f32::midpoint(lo, hi);
        if half <= 0. || split <= r[axis] || split >= r[axis + 2] {
            return Err(SamplingError("slice lost precision"));
        }
        a[axis + 2] = split;
        b[axis] = split;
        self.cuts[id] = Cut { axis, split };
        self.split(sat, id * 2, a)?;
        self.split(sat, id * 2 + 1, b)
    }
    fn density(&self, r: [f32; 4]) -> AreaPdf {
        AreaPdf::known((self.boxes.len() as f32 * (r[2] - r[0]) * (r[3] - r[1])).recip())
    }
    #[must_use]
    pub const fn depth(&self) -> u32 {
        self.depth
    }
    #[must_use]
    pub fn data(&self) -> &[[f32; 4]] {
        &self.boxes
    }
    #[must_use]
    pub fn sample(&self, bits: u32) -> Draw<[f32; 2], Area> {
        let r = self.boxes[((u64::from(bits) << self.depth) >> 32) as usize];
        let uv = sobol_pair(bits << self.depth);
        let value =
            std::array::from_fn(|i| (r[i] + uv[i] * (r[i + 2] - r[i])).min(r[i + 2].next_down()));
        Draw {
            value,
            probability: self.density(r),
        }
    }
    #[must_use]
    pub fn pdf(&self, uv: [f32; 2]) -> Option<AreaPdf> {
        if !uv.into_iter().all(valid) {
            return None;
        }
        let mut id = 1;
        while id < self.boxes.len() {
            let c = self.cuts[id];
            id = id * 2 + usize::from(uv[c.axis] >= c.split);
        }
        Some(self.density(self.boxes[id - self.boxes.len()]))
    }
}
