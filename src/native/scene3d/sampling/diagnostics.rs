//! Analytic pixel integrals, plus metrics on errors rather than raw images.
//!
//! The moving fixture translates one pixel per frame. Its exact motion is
//! known, so disocclusions can be excluded without an optical flow estimate.
use super::SamplingError;
use std::f64::consts::TAU;

#[derive(Clone, Copy, Debug, Default)]
pub struct ErrorStats {
    pub bias: f64,
    pub mae: f64,
    pub rmse: f64,
    pub variance: f64,
    pub max: f64,
}
impl ErrorStats {
    /// # Errors
    /// Empty, mismatched or non-finite inputs cannot certify a sampler.
    pub fn measure(samples: &[f32], reference: &[f32]) -> Result<Self, SamplingError> {
        if samples.len() != reference.len() || samples.is_empty() {
            return Err(SamplingError("invalid comparison size"));
        }
        let mut result = Self::default();
        for (&s, &r) in samples.iter().zip(reference) {
            let e = f64::from(s) - f64::from(r);
            if !e.is_finite() {
                return Err(SamplingError("non-finite estimate"));
            }
            result.bias += e;
            result.mae += e.abs();
            result.max = result.max.max(e.abs());
            result.rmse += e * e;
        }
        let n = samples.len() as f64;
        result.bias /= n;
        result.mae /= n;
        let mse = result.rmse / n;
        result.variance = (mse - result.bias * result.bias).max(0.);
        result.rmse = mse.sqrt();
        Ok(result)
    }
}

/// Reference values in linear units. Each row band stresses a different integral.
#[must_use]
pub fn reference([x, y]: [u32; 2], offset: u32) -> f32 {
    let x = x.wrapping_sub(offset) & 63;
    let q = ((13 * x + (y & 63) * 7) & 63) as f32 / 64.;
    match y % 5 {
        0 => 0.5,         // 8x8 checker
        1 => 0.03125,     // periodic line, width 1/32
        2 => 1. / 33.,    // specular-like power lobe
        3 => q * q * 0.5, // unoccluded triangle
        _ => 1.,          // 64 times unit intensity over 1/64
    }
}

/// Monte Carlo integrand for tests and independent CPU comparisons.
#[must_use]
pub fn signal([x, y]: [u32; 2], offset: u32, [u, v]: [f32; 2]) -> f32 {
    let x = x.wrapping_sub(offset) & 63;
    let q = ((13 * x + (y & 63) * 7) & 63) as f32 / 64.;
    match y % 5 {
        0 => f32::from(((8. * u) as u32 ^ (8. * v) as u32 ^ x) & 1 != 0),
        1 => f32::from((u + q).fract() < 0.03125),
        2 => (u + q).fract().powi(32),
        3 => f32::from(u + v < q),
        _ => 64. * f32::from((u + q).fract() < 0.125 && v < 0.125),
    }
}

/// RMS change in the error after exact horizontal motion compensation.
/// # Errors
/// Both frames must cover the same nonempty image with overlapping columns.
pub fn flicker(
    previous: &[f32],
    current: &[f32],
    width: usize,
    dx: usize,
) -> Result<f64, SamplingError> {
    if width <= dx
        || previous.len() != current.len()
        || previous.is_empty()
        || !previous.len().is_multiple_of(width)
    {
        return Err(SamplingError("invalid motion comparison"));
    }
    let mut sum = 0.;
    for (a, b) in previous
        .chunks_exact(width)
        .zip(current.chunks_exact(width))
    {
        for (&old, &new) in a.iter().zip(&b[dx..]) {
            sum += (f64::from(old) - f64::from(new)).powi(2);
        }
    }
    if !sum.is_finite() {
        return Err(SamplingError("invalid motion residual"));
    }
    Ok((sum / (previous.len() / width * (width - dx)) as f64).sqrt())
}

#[derive(Clone, Copy, Debug)]
pub struct Spectrum {
    /// Fraction of AC energy inside the central one-eighth of the sampling frequency.
    pub low_fraction: f64,
    /// Largest single non-DC bin as a fraction of all AC energy.
    pub peak_fraction: f64,
}

fn fft(row: &mut [[f64; 2]]) {
    let bits = row.len().ilog2();
    for i in 0..row.len() {
        let j = i.reverse_bits() >> (usize::BITS - bits);
        if i < j {
            row.swap(i, j);
        }
    }
    for b in 1..=bits {
        let n = 1 << b;
        for block in row.chunks_exact_mut(n) {
            for k in 0..n / 2 {
                let (s, c) = (-TAU * k as f64 / n as f64).sin_cos();
                let [r, i] = block[k + n / 2];
                let (u, v) = (c * r - s * i, s * r + c * i);
                let [x, y] = block[k];
                block[k] = [x + u, y + v];
                block[k + n / 2] = [x - u, y - v];
            }
        }
    }
}

/// Radix-2 2D power spectrum of a scalar error map. DC is measured separately as bias.
/// # Errors
/// Requires a finite, square power-of-two image of at least 2x2.
pub fn spectrum(values: &[f32]) -> Result<Spectrum, SamplingError> {
    let n = values.len().isqrt();
    if n < 2
        || !n.is_power_of_two()
        || n * n != values.len()
        || values.iter().any(|v| !v.is_finite())
    {
        return Err(SamplingError("expected square radix-2 image"));
    }
    let mut a: Vec<_> = values.iter().map(|&x| [f64::from(x), 0.]).collect();
    for row in a.chunks_exact_mut(n) {
        fft(row);
    }
    for x in 0..n {
        for y in 0..x {
            a.swap(y * n + x, x * n + y);
        }
    }
    let (mut low, mut peak, mut total) = (0., 0.0f64, 0.);
    for (y, row) in a.chunks_exact_mut(n).enumerate() {
        fft(row);
        for (x, &[r, i]) in row.iter().enumerate() {
            if x == 0 && y == 0 {
                continue;
            }
            let f = x.min(n - x).pow(2) + y.min(n - y).pow(2);
            let e = r * r + i * i;
            total += e;
            peak = peak.max(e);
            if f <= (n / 8).pow(2) {
                low += e;
            }
        }
    }
    Ok(Spectrum {
        low_fraction: low / total.max(f64::MIN_POSITIVE),
        peak_fraction: peak / total.max(f64::MIN_POSITIVE),
    })
}
