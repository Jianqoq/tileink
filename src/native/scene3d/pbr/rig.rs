//! Punctual lighting and a four-split directional shadow atlas. The camera
//! fit reduces XY coverage per split while retaining the full caster Z range.
use super::{Environment, Lighting, Mat4, NativeError, Row, View, invalid};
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
    pub lights: &'a [Light],
    /// Fit four stabilized frustum splits inside the primary shadow volume.
    pub cascades: bool,
    pub probes: Option<super::ProbeGrid<'a>>,
    /// Share the directional atlas with six perspective faces per punctual light.
    pub local_shadows: bool,
}
impl<'a> From<Lighting<'a>> for Illumination<'a> {
    fn from(primary: Lighting<'a>) -> Self {
        Self {
            primary,
            environment: None,
            lights: &[],
            cascades: false,
            probes: None,
            local_shadows: false,
        }
    }
}
fn axis(v: Vec3) -> Result<Vec3, NativeError> {
    v.try_normalize()
        .ok_or_else(|| invalid("invalid light direction"))
}
impl Light {
    fn encode(self) -> Result<[[f32; 4]; 3], NativeError> {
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

pub(super) struct ShadowAtlas {
    pub clip: Vec<Mat4>,
    pub atlas: Vec<Mat4>,
}
impl Illumination<'_> {
    /// Pack all requested shadows into the existing depth atlas. Local
    /// lights use six perspective faces with the same basis as `local_pcf`.
    pub(super) fn encode(
        &self,
        header: &mut Row,
        view: View,
        size: [u32; 2],
        shadow: Mat4,
    ) -> Result<Option<ShadowAtlas>, NativeError> {
        let mut clip = self.directional(header, view, size, shadow)?;
        let directional = clip.len();
        if self.primary.shadow.is_some() && self.local_shadows {
            for (i, light) in self.lights.iter().enumerate() {
                let (Light::Point {
                    position, range, ..
                }
                | Light::Spot {
                    position, range, ..
                }) = *light
                else {
                    continue;
                };
                let perspective = glam::camera::rh::proj::directx::perspective(
                    std::f32::consts::FRAC_PI_2,
                    1.,
                    range * 0.001,
                    range,
                );
                header[84 + i / 4][i % 4] = clip.len() as f32;
                for forward in [
                    Vec3::X,
                    Vec3::NEG_X,
                    Vec3::Y,
                    Vec3::NEG_Y,
                    Vec3::Z,
                    Vec3::NEG_Z,
                ] {
                    let up = if forward.y == 0. { Vec3::Y } else { Vec3::Z };
                    let right = forward.cross(up);
                    let view = Mat4::from_cols(
                        right.extend(0.),
                        up.extend(0.),
                        (-forward).extend(0.),
                        Vec4::W,
                    )
                    .transpose()
                        * Mat4::from_translation(-position);
                    let projection = perspective * view;
                    if !projection.is_finite() {
                        return Err(invalid("local light projection overflow"));
                    }
                    clip.push(projection);
                }
            }
        }
        if clip.len() == 1 {
            return Ok(None);
        }
        let mut grid = (clip.len() as f32).sqrt().ceil() as u32;
        if grid > size[0].min(size[1]) {
            clip.truncate(directional);
            header[84..88].fill([0.; 4]);
            if directional == 1 {
                return Ok(None);
            }
            grid = 2;
        }
        header[83][0] = grid as f32;
        let atlas = clip
            .iter()
            .enumerate()
            .map(|(i, p)| tile_transform(size, i, grid) * *p)
            .collect();
        Ok(Some(ShadowAtlas { clip, atlas }))
    }
    fn directional(
        &self,
        header: &mut Row,
        view: View,
        size: [u32; 2],
        shadow: Mat4,
    ) -> Result<Vec<Mat4>, NativeError> {
        if self.lights.len() > 16 {
            return Err(invalid("at most sixteen additional lights"));
        }
        header[16][1] = f32::from(self.environment.is_some());
        header[16][2] = self.lights.len() as f32;
        for (index, light) in self.lights.iter().enumerate() {
            let start = 35 + 3 * index;
            header[start..start + 3].copy_from_slice(&light.encode()?);
        }
        let Some(volume) = self
            .primary
            .shadow
            .filter(|_| self.cascades && size[0] >= 4 && size[1] >= 4)
        else {
            return Ok(vec![shadow]);
        };
        let center = -view.camera.transform_point3(volume.center).z;
        let far = view.far.min(center + volume.radius);
        let near = view.near.max(center - volume.radius);
        if far <= near {
            return Ok(vec![shadow]);
        }
        let camera = view.camera.inverse();
        let sy = (view.vertical_fov * 0.5).tan();
        let sx = sy * size[0] as f32 / size[1] as f32;
        header[16][3] = 1.;
        header[34] = (-view.camera.row(2)).to_array();
        let mut clip = vec![Mat4::IDENTITY; 4];
        let mut previous = near;
        for (i, projection) in clip.iter_mut().enumerate() {
            let t = (i + 1) as f32 / 4.;
            let end = 0.65 * near * (far / near).powf(t) + 0.35 * (near + (far - near) * t);
            header[33][i] = end;
            let mut lo = Vec3::ONE;
            let mut hi = -lo;
            for z in [previous, end] {
                for x in [-sx, sx] {
                    for y in [-sy, sy] {
                        let p = shadow
                            .transform_point3(camera.transform_point3(Vec3::new(x, y, -1.) * z));
                        lo = lo.min(p);
                        hi = hi.max(p);
                    }
                }
            }
            let fit = |a: f32, b: f32, n: u32| {
                let (a, b) = (a.max(-1.), b.min(1.));
                if b <= a {
                    return (1., 0.);
                }
                let half = ((b - a) * 0.5 + 4. / n as f32).min(1.);
                let texel = 4. * half / n as f32;
                let midpoint = a.midpoint(b).clamp(half - 1., 1. - half);
                (1. / half, -(midpoint / texel).round() * texel / half)
            };
            let (x, dx) = fit(lo.x, hi.x, size[0]);
            let (y, dy) = fit(lo.y, hi.y, size[1]);
            let matrix = Mat4::from_translation(Vec3::new(dx, dy, 0.))
                * Mat4::from_scale(Vec3::new(x, y, 1.))
                * shadow;
            if !matrix.is_finite() {
                return Err(invalid("shadow cascade overflow"));
            }
            let start = 17 + 4 * i;
            header[start..start + 4].copy_from_slice(&matrix.to_cols_array_2d());
            *projection = matrix;
            previous = end;
        }
        Ok(clip)
    }
}

// Match the integer PCF origin even with an odd viewport. The last
// unused row or column cannot contribute to any neighbouring cascade.
fn tile_transform([w, h]: [u32; 2], i: usize, grid: u32) -> Mat4 {
    let x = (w / grid) as f32 / w as f32;
    let y = (h / grid) as f32 / h as f32;
    let offset = Vec3::new(
        x * (1 + 2 * (i % grid as usize)) as f32 - 1.,
        1. - y * (1 + 2 * (i / grid as usize)) as f32,
        0.,
    );
    Mat4::from_translation(offset) * Mat4::from_scale(Vec3::new(x, y, 1.))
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
    #[test]
    fn odd_shadow_extent_uses_four_whole_non_overlapping_tiles() {
        for i in 0..4 {
            let matrix = tile_transform([65, 37], i, 2);
            let corner = matrix.transform_point3(Vec3::new(-1., 1., 0.));
            assert!(((corner.x + 1.) * 32.5 - (i % 2 * 32) as f32).abs() < 0.0001);
            assert!(((1. - corner.y) * 18.5 - (i / 2 * 18) as f32).abs() < 0.0001);
        }
    }
}
