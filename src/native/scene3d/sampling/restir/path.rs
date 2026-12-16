//! A key identifies a light endpoint, a secondary vertex, or an entire
//! random stream. Replay a path with the same variates at the new receiver.
//! A connection replaces a suffix only if the reverse shift chooses the
//! same vertex. Source and destination densities use the same measure.
use super::{Enhancements, Result, Settings, Strategy, invalid};
use std::f32::consts::PI;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Endpoint {
    Emission,
    NextEvent,
}

#[derive(Clone, Copy, Debug)]
pub struct Edge {
    pub distance_squared: f32,
    /// Absolute projected cosines at the two endpoints.
    pub cosines: [f32; 2],
    /// Forward and reverse directional sampling densities.
    pub pdf: [f32; 2],
    /// Density of continuing past the reconnected vertex. The last
    /// vertex has unit continuation density.
    pub continuation_pdf: f32,
    pub roughness: [f32; 2],
    /// Skip the inverse footprint test at diffuse or emitting endpoints.
    pub diffuse: bool,
}
impl Edge {
    fn valid(self, last: bool) -> bool {
        self.distance_squared.is_normal()
            && self.distance_squared > 0.
            && self
                .cosines
                .into_iter()
                .chain(self.roughness)
                .all(|x| (0.0..=1.).contains(&x))
            && self
                .pdf
                .into_iter()
                .chain([self.continuation_pdf])
                .all(|x| x.is_finite() && x >= 0.)
            && (last || self.continuation_pdf > 0.)
    }

    /// Solid angle per unit area at the far vertex.
    #[must_use]
    pub fn geometry(self) -> f32 {
        self.cosines[1] / self.distance_squared
    }

    pub(super) fn connection(self, s: Settings, area: f32, last: bool, nee: bool) -> bool {
        if s.strategy == Strategy::Indirect {
            return true;
        }
        if last && nee && s.uses(Enhancements::FORCE_NEE) {
            return true;
        }
        if self.roughness[0] < s.min_roughness {
            return false;
        }
        if !s.uses(Enhancements::FOOTPRINTS) {
            return self.roughness[1] >= s.min_roughness
                && self.distance_squared >= s.min_distance * s.min_distance;
        }
        let scale = s.footprint_scale * area;
        self.distance_squared >= scale * self.pdf[0] * self.cosines[1]
            && (last
                || self.diffuse
                || self.distance_squared >= scale * self.pdf[1] * self.cosines[0])
    }
}

/// The caller supplies the RGB integrand in the local measure, including
/// technique MIS when techniques overlap.
///
/// Keep visibility separate so it
/// is re-evaluated in the receiving domain. Key identity includes the
/// random seed and the retained suffix, not screen coordinates.
#[derive(Clone, Debug)]
pub struct Path {
    pub rgb: [f32; 3],
    pub visibility: f32,
    pub endpoint: Endpoint,
    /// Stable sampled-lobe/topology identifier. A change rejects the shift.
    pub topology: u32,
    pub edges: Vec<Edge>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Signature {
    pub topology: u32,
    pub endpoint: Endpoint,
    pub length: u32,
    /// Zero is a complete replay, positive indices are one-based.
    pub reconnect: u32,
}

#[derive(Clone, Copy, Debug)]
pub struct Evaluation {
    pub signature: Signature,
    pub rgb: [f32; 3],
    pub density: f32,
}
impl Evaluation {
    #[must_use]
    pub fn target(self) -> f32 {
        self.rgb[0] * 0.2126 + self.rgb[1] * 0.7152 + self.rgb[2] * 0.0722
    }
    /// Absolute Jacobian for changing local coordinates. A failed
    /// bidirectional check has zero support and must not be clamped.
    #[must_use]
    pub fn jacobian_to(self, other: Self) -> Option<f32> {
        let j = other.density / self.density;
        (self.signature == other.signature && j.is_normal() && j > 0.).then_some(j)
    }
}

/// Primary projected footprint for the dual-density threshold.
/// Non-positive, grazing and invalid hits have no finite footprint.
#[must_use]
pub fn primary_footprint(distance_squared: f32, view_cosine: f32) -> Option<f32> {
    let area = 4. * PI * distance_squared / view_cosine;
    (view_cosine > 0. && view_cosine <= 1. && area.is_normal() && area > 0.).then_some(area)
}

impl Path {
    pub(super) fn validate(&self, mode: Strategy) -> Result<()> {
        let n = self.edges.len();
        if n == 0
            || n > 255
            || self.topology >= 1 << 24
            || (mode == Strategy::Direct && n != 1)
            || (mode == Strategy::Indirect && n < 2)
            || !self.rgb.iter().all(|&x| x >= 0. && x.is_finite())
            || !(0.0..=1.).contains(&self.visibility)
            || self
                .edges
                .iter()
                .enumerate()
                .any(|(i, e)| !e.valid(i + 1 == n))
        {
            return invalid("invalid path geometry, support or strategy");
        }
        Ok(())
    }
    /// # Errors
    /// Rejects malformed paths and invalid settings. Singular connections
    /// are retained for local sampling but have no cross-domain support.
    pub fn evaluate(&self, settings: Settings, primary: f32) -> Result<Evaluation> {
        self.validate(settings.strategy)?;
        settings.validate()?;
        if !(primary > 0. && primary.is_finite()) {
            return invalid("invalid footprint");
        }
        Ok(self.map(settings, primary))
    }
    pub(super) fn map(&self, s: Settings, area: f32) -> Evaluation {
        let mut sig = Signature {
            topology: self.topology,
            endpoint: self.endpoint,
            length: self.edges.len() as u32,
            reconnect: 0,
        };
        let mut density = 1.;
        if s.strategy != Strategy::Direct {
            for (i, &edge) in self.edges.iter().enumerate() {
                let last = i + 1 == self.edges.len();
                if !edge.connection(s, area, last, self.endpoint == Endpoint::NextEvent) {
                    continue;
                }
                sig.reconnect = i as u32 + 1;
                density = edge.geometry();
                if s.strategy != Strategy::Indirect {
                    density *= edge.pdf[0] * if last { 1. } else { edge.continuation_pdf };
                }
                break;
            }
        }
        Evaluation {
            signature: sig,
            rgb: self.rgb.map(|v| v * self.visibility),
            density,
        }
    }
}
