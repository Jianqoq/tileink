//! RGB photometry in metre-based scenes. Values remain linear. A profile
//! modulates intensity after light selection, including replayed connections.
use super::{GpuLights, Light, LightKind, Result, invalid};
use glam::Vec3;
use std::f32::consts::{PI, TAU};

impl Light {
    /// Directional RGB channels in lux, measured on a perpendicular surface.
    #[must_use]
    pub const fn lux(direction: [f32; 3], illuminance: [f32; 3]) -> Self {
        Self::new(LightKind::Directional { direction }, illuminance)
    }
    /// Convert total RGB flux (lm) to intensity (cd) or one-sided panel
    /// luminance (cd/m²). The spot law has a quadratic ramp in cosine.
    /// # Errors
    /// Infinite lights, degenerate emitters or invalid flux.
    pub fn lumens(kind: LightKind, flux: [f32; 3]) -> Result<Self> {
        let measure = match kind {
            LightKind::Point { .. } => 2. * TAU,
            LightKind::Spot {
                inner_angle: i,
                outer_angle: o,
                ..
            } => TAU * (1. - i.cos() + (i.cos() - o.cos()) / 3.),
            LightKind::Rectangle { edge_u, edge_v, .. } => {
                PI * Vec3::from(edge_u).cross(edge_v.into()).length()
            }
            LightKind::Directional { .. } => {
                return Err(invalid("directional light requires illuminance"));
            }
        };
        let light = Self::new(kind, flux.map(|x| x / measure));
        light.pack()?;
        Ok(light)
    }
}

/// LM-63 Type C, TILT=NONE. Imported candelas include the file multiplier.
/// The forward axis is vertical zero, C0 lies along the projected tangent.
#[derive(Clone, Debug)]
pub struct IesProfile {
    v: Vec<f32>,
    h: Vec<f32>,
    data: Vec<f32>,
    axis: Vec3,
    right: Vec3,
    peak: f32,
}

impl IesProfile {
    /// # Errors
    /// Reject unsupported tilt, angular coverage, units, truncated or invalid data.
    pub fn parse(text: &str, forward: [f32; 3], c0: [f32; 3]) -> Result<Self> {
        let err = || invalid("invalid or unsupported LM-63 Type C profile");
        let axis = Vec3::from(forward).try_normalize().ok_or_else(err)?;
        let right = Vec3::from(c0)
            .reject_from_normalized(axis)
            .try_normalize()
            .ok_or_else(err)?;
        let mut lines = text.lines();
        if lines.find(|s| s.trim().starts_with("TILT=")).map(str::trim) != Some("TILT=NONE") {
            return Err(err());
        }
        let mut numbers = lines
            .flat_map(|line| line.split(|c: char| c.is_ascii_whitespace() || c == ','))
            .filter(|s| !s.is_empty());
        let mut take = || {
            numbers
                .next()
                .and_then(|s| s.parse::<f32>().ok())
                .filter(|x| x.is_finite())
                .ok_or_else(err)
        };
        let mut header = [0.; 13];
        for x in &mut header {
            *x = take()?;
        }
        let factor = header[2];
        let [nv, nh] = [header[3] as usize, header[4] as usize];
        if !(2..=4096).contains(&nv)
            || !(1..=4096).contains(&nh)
            || header[3] != nv as f32
            || header[4] != nh as f32
            || header[5] != 1.
            || !matches!(header[6], 1. | 2.)
            || factor <= 0.
        {
            return Err(err());
        }
        let mut read = |n: usize| {
            std::iter::repeat_with(&mut take)
                .take(n)
                .collect::<Result<Vec<_>>>()
        };
        let v = read(nv)?;
        let h = read(nh)?;
        let mut data = read(nv * nh)?;
        let ordered = |x: &[f32]| x.windows(2).all(|p| p[0] < p[1]);
        if numbers.next().is_some()
            || !ordered(&v)
            || !ordered(&h)
            || v[0] < 0.
            || v[nv - 1] > 180.
            || h[0] != 0.
            || !matches!(h[nh - 1], 0. | 90. | 180. | 360.)
        {
            return Err(err());
        }
        let mut peak = 0_f32;
        for x in &mut data {
            *x *= factor;
            if !x.is_finite() || *x < 0. {
                return Err(err());
            }
            peak = peak.max(*x);
        }
        if peak <= 0. {
            return Err(err());
        }
        Ok(Self {
            v,
            h,
            data,
            axis,
            right,
            peak,
        })
    }
    #[must_use]
    pub const fn peak_candela(&self) -> f32 {
        self.peak
    }
}

impl GpuLights {
    /// Attach a normalized intensity distribution to a point source. To
    /// reproduce measured intensity use `peak_candela` times the lamp tint as
    /// the source intensity. Updating a list preserves profiles by slot.
    /// # Errors
    /// Invalid zero-based point light index.
    pub fn set_ies(&mut self, index: usize, profile: Option<IesProfile>) -> Result<()> {
        if !matches!(
            self.source.get(index).map(|l| l.kind),
            Some(LightKind::Point { .. })
        ) {
            return Err(invalid("IES requires a point emitter"));
        }
        if let Some(p) = profile {
            self.profiles.insert(index, p);
        } else {
            self.profiles.remove(&index);
        }
        Ok(())
    }
    pub(super) fn append_profiles(&self, raw: &mut Vec<[u32; 4]>) {
        let start = raw.len();
        raw[5][0] = start as u32;
        raw[5][1] = self.profiles.len() as u32;
        raw.resize(start + self.profiles.len(), [0; 4]);
        for (i, (&index, p)) in self.profiles.iter().enumerate() {
            raw[start + i] = [
                index as u32 + 1,
                raw.len() as u32,
                p.v.len() as u32,
                p.h.len() as u32,
            ];
            raw.push(p.axis.extend(0.).to_array().map(f32::to_bits));
            raw.push(p.right.extend(0.).to_array().map(f32::to_bits));
            for &s in p.v.iter().chain(&p.h) {
                raw.push([s.to_bits(), 0, 0, 0]);
            }
            for &s in &p.data {
                raw.push([(s / p.peak).to_bits(), 0, 0, 0]);
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn flux_matches_integral() {
        let p = Light::lumens(LightKind::Point { position: [0.; 3] }, [4. * PI; 3]).unwrap();
        assert_eq!(p.emission, [1.; 3]);
        let q = Light::lumens(
            LightKind::Rectangle {
                center: [0.; 3],
                edge_u: [1., 0., 0.],
                edge_v: [1., 2., 0.],
            },
            [2. * PI; 3],
        )
        .unwrap();
        assert_eq!(q.emission, [1.; 3]);
    }
    #[test]
    fn photometric_files_are_checked() {
        let data = "IESNA:LM-63-2002\nTILT=NONE\n1 -1 2 3 1 1 2 0 0 0 1 1 1\n0 90 180 0 100 50 0";
        let read = |s: &str| IesProfile::parse(s, [0., 0., 1.], [1., 0., 0.]);
        assert_eq!(read(data).unwrap().peak_candela(), 200.);
        for bad in [
            data.replace("NONE", "INCLUDE"),
            data.replace("90", "180"),
            data.replace("100", "NaN"),
            data.replace("50 0", "50"),
        ] {
            assert!(read(&bad).is_err());
        }
    }
}
