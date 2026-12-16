use super::{Discrete, Draw, Pmf, SamplingError, shape, total, valid};

#[derive(Clone, Debug)]
pub struct Cdf(Vec<f32>);
impl Cdf {
    /// # Errors
    /// Rejects invalid weights and intervals that collapse at GPU precision.
    pub fn new(weights: &[f32]) -> Result<Self, SamplingError> {
        let sum = total(weights)?;
        let mut prefix = 0.;
        let mut c = Vec::with_capacity(weights.len());
        for &w in weights {
            prefix += f64::from(w);
            let end = (prefix / sum) as f32;
            if w > 0. && end <= c.last().copied().unwrap_or_default() {
                return Err(SamplingError(
                    "CDF interval lost precision, use an alias table",
                ));
            }
            c.push(end);
        }
        Ok(Self(c))
    }
    #[must_use]
    pub fn data(&self) -> &[f32] {
        &self.0
    }
    #[must_use]
    pub fn pmf(&self, i: usize) -> Option<Pmf> {
        let start = if i == 0 { 0. } else { *self.0.get(i - 1)? };
        Some(Pmf::known(*self.0.get(i)? - start))
    }
    #[must_use]
    pub fn sample(&self, u: f32) -> Option<Draw<usize, Discrete>> {
        if !valid(u) {
            return None;
        }
        let i = self.0.partition_point(|&v| v <= u);
        Some(Draw {
            value: i,
            probability: self.pmf(i)?,
        })
    }
}

/// Vose alias method. The entry is (threshold, alternate, probability,
/// padding) in the same float4 ABI that the device uses.
#[derive(Clone, Debug)]
pub struct AliasTable(Vec<[f32; 4]>);
impl AliasTable {
    /// # Errors
    /// Requires nonnegative, finite weights with representable positive mass.
    pub fn new(weights: &[f32]) -> Result<Self, SamplingError> {
        let sum = total(weights)?;
        let n = weights.len();
        let mut entries = Vec::with_capacity(n);
        let mut scaled = Vec::with_capacity(n);
        for (i, &x) in weights.iter().enumerate() {
            let p = f64::from(x) / sum;
            if x > 0. && p as f32 == 0. {
                return Err(SamplingError("unrepresentable alias mass"));
            }
            entries.push([1., i as f32, p as f32, 0.]);
            scaled.push(p * n as f64);
        }
        let (mut small, mut large): (Vec<_>, Vec<_>) = (0..n).partition(|&i| scaled[i] < 1.);
        while let (Some(i), Some(j)) = (small.pop(), large.pop()) {
            entries[i][0] = scaled[i] as f32;
            entries[i][1] = j as f32;
            scaled[j] -= 1. - scaled[i];
            if scaled[j] < 1. {
                small.push(j);
            } else {
                large.push(j);
            }
        }
        Ok(Self(entries))
    }
    #[must_use]
    pub fn data(&self) -> &[[f32; 4]] {
        &self.0
    }
    #[must_use]
    pub fn pmf(&self, i: usize) -> Option<Pmf> {
        Some(Pmf::known(self.0.get(i)?[2]))
    }
    #[must_use]
    pub fn sample(&self, [u, v]: [f32; 2]) -> Option<Draw<usize, Discrete>> {
        if !valid(u) || !valid(v) {
            return None;
        }
        let col = (u * self.0.len() as f32) as usize;
        let [threshold, other, ..] = self.0[col];
        let i = if v < threshold { col } else { other as usize };
        Some(Draw {
            value: i,
            probability: self.pmf(i)?,
        })
    }
}

/// Exact separable marginal and conditional distributions for a 2D map.
///
/// The GPU layout is the row CDF followed by one CDF per row. Empty rows
/// are never selected and therefore need no surrogate probability mass.
#[derive(Clone, Debug)]
pub struct Grid {
    size: [usize; 2],
    data: Vec<f32>,
}
impl Grid {
    /// # Errors
    /// Invalid size, weights or a collapsed interval.
    pub fn new(size: [usize; 2], weights: &[f32]) -> Result<Self, SamplingError> {
        let sum = shape(size, weights)?;
        let [w, h] = size;
        let mut rows = Vec::with_capacity(h);
        let mut data = vec![0.; h];
        for row in weights.chunks_exact(w) {
            let mass = row.iter().copied().map(f64::from).sum::<f64>();
            rows.push((mass / sum) as f32);
            if mass > 0. {
                if rows.last() == Some(&0.) {
                    return Err(SamplingError("unrepresentable row mass"));
                }
                data.extend(Cdf::new(row)?.0);
            } else {
                data.resize(data.len() + w, 0.);
            }
        }
        let marginal = Cdf::new(&rows)?;
        // Row and column intervals can both survive conversion yet their
        // product may vanish (including flush-to-zero on GPU).
        for (y, row) in data[h..].chunks_exact(w).enumerate() {
            let pm = marginal.0[y] - if y == 0 { 0. } else { marginal.0[y - 1] };
            let mut last = 0.;
            for &v in row {
                if v > last && !(pm * (v - last)).is_normal() {
                    return Err(SamplingError("unrepresentable grid mass"));
                }
                last = v;
            }
        }
        data[..h].copy_from_slice(marginal.data());
        Ok(Self { size, data })
    }
    #[must_use]
    pub fn data(&self) -> &[f32] {
        &self.data
    }
    #[must_use]
    pub const fn size(&self) -> [usize; 2] {
        self.size
    }
    fn row(&self, y: usize) -> &[f32] {
        let [w, h] = self.size;
        &self.data[h + y * w..h + (y + 1) * w]
    }
    #[must_use]
    pub fn pmf(&self, [x, y]: [usize; 2]) -> Option<Pmf> {
        let [w, h] = self.size;
        if x >= w || y >= h {
            return None;
        }
        let mass = |cdf: &[f32], i: usize| cdf[i] - if i > 0 { cdf[i - 1] } else { 0. };
        Some(Pmf::known(mass(self.row(y), x) * mass(&self.data, y)))
    }
    #[must_use]
    pub fn sample(&self, [u, v]: [f32; 2]) -> Option<Draw<[usize; 2], Discrete>> {
        if !valid(u) || !valid(v) {
            return None;
        }
        let y = self.data[..self.size[1]].partition_point(|&p| p <= v);
        let x = self.row(y).partition_point(|&p| p <= u);
        Some(Draw {
            value: [x, y],
            probability: self.pmf([x, y])?,
        })
    }
}
