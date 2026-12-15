//! Punctual light descriptors shared by surface shading and ray transport.
use super::{Environment, Lighting, NativeError, Row, invalid};
use glam::{Vec3, Vec4};

/// Additional lights use linear RGB. A directional source specifies incoming
/// irradiance, a point or spot source specifies intensity at one world unit.
#[derive(Clone, Copy, Debug)]
pub enum Light {
    Directional {
        toward: Vec3,
        irradiance: Vec3,
    },
    Point {
        position: Vec3,
        intensity: Vec3,
        range: f32,
    },
    /// Outgoing axis, with inner and outer half-angles in radians.
    Spot {
        position: Vec3,
        axis: Vec3,
        intensity: Vec3,
        range: f32,
        inner: f32,
        outer: f32,
    },
}

/// Per-view layered lighting. A prepared environment replaces the primary
/// equirectangular texture while retaining its exposure and environment gain.
#[derive(Clone, Copy)]
pub struct Illumination<'a> {
    pub primary: Lighting<'a>,
    pub environment: Option<&'a Environment>,
    /// Generate a sky and its IBL using the primary light. Exclusive with an HDRI.
    pub atmosphere: Option<super::Atmosphere>,
    /// Composite the prepared environment behind geometry in linear HDR.
    pub background: bool,
    pub ocean: super::Ocean,
    pub lights: &'a [Light],
    /// Apparent radius of the sun in radians for shadow rays.
    pub angular_radius: f32,
    /// Camera paths replace forward shading. The raster prepass still supplies
    /// visibility and motion to reconstruction and editor picking.
    pub paths: Option<&'a super::trace::Scene<'a>>,
}
impl<'a> From<Lighting<'a>> for Illumination<'a> {
    fn from(primary: Lighting<'a>) -> Self {
        Self {
            primary,
            environment: None,
            atmosphere: None,
            background: false,
            ocean: super::Ocean::default(),
            lights: &[],
            angular_radius: 0.00465,
            paths: None,
        }
    }
}
fn axis(v: Vec3) -> Result<Vec3, NativeError> {
    v.try_normalize()
        .ok_or_else(|| invalid("invalid light direction"))
}
impl Light {
    pub(super) fn encode(self) -> Result<[[f32; 4]; 3], NativeError> {
        let (pos, color, cone) = match self {
            Self::Directional { toward, irradiance } => (
                axis(toward)?.extend(-1.),
                irradiance.extend(-1.),
                Vec4::ZERO,
            ),
            Self::Point {
                position,
                intensity,
                range,
            } => (position.extend(range), intensity.extend(-1.), Vec4::ZERO),
            Self::Spot {
                position,
                axis: direction,
                intensity,
                range,
                inner,
                outer,
            } => {
                if !(0.0..outer).contains(&inner)
                    || outer > std::f32::consts::FRAC_PI_2
                    || inner.cos() <= outer.cos()
                {
                    return Err(invalid("invalid spotlight cone"));
                }
                (
                    position.extend(range),
                    intensity.extend(inner.cos()),
                    axis(direction)?.extend(outer.cos()),
                )
            }
        };
        if !pos.is_finite()
            || !color.is_finite()
            || color.truncate().min_element() < 0.
            // Radiance is clamped at the half-float output. Point and spot
            // intensities live in f32 rows *before* inverse-square falloff.
            // Reserve the maximum gain used by the shader's distance guard.
            || color.truncate().max_element() > if matches!(self, Self::Directional { .. }) {
                65504.
            } else {
                f32::MAX * 1e-6
            }
            || (!matches!(self, Self::Directional { .. }) && pos.w <= 0.)
        {
            return Err(invalid("invalid light position, range or intensity"));
        }
        Ok([pos.to_array(), color.to_array(), cone.to_array()])
    }
}

impl Illumination<'_> {
    pub(super) fn encode_lights(&self, header: &mut Row) -> Result<(), NativeError> {
        if !self.angular_radius.is_finite() || !(0.0..=1.0).contains(&self.angular_radius) {
            return Err(invalid("invalid sun angular radius"));
        }
        if self.lights.len() > 16 {
            return Err(invalid("at most 16 additional lights are supported"));
        }
        header[16][2] = self.lights.len() as f32;
        for (index, light) in self.lights.iter().enumerate() {
            let start = 35 + 3 * index;
            header[start..start + 3].copy_from_slice(&light.encode()?);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn point_intensity_is_not_half_precision_radiance() {
        let encode = |energy| {
            Light::Point {
                position: Vec3::new(0., 300., 0.),
                intensity: Vec3::splat(energy),
                range: 1500.,
            }
            .encode()
        };
        assert_eq!(encode(90_000.).unwrap()[1][0], 90_000.);
        for bad in [f32::INFINITY, f32::NAN, -1.] {
            assert!(encode(bad).is_err());
        }
    }
}
