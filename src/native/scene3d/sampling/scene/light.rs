//! Analytic emitters have no triangles. Moving a lamp changes the
//! proposal distribution but must not invalidate BLAS, TLAS or hits.
use super::light_distribution::{self, BLOCK};
use super::mesh_light::Sources;
use super::{Result, SamplingDevice, invalid};
use crate::NativeTexture;
use glam::Vec3;
use std::cell::OnceCell;
use std::rc::Rc;

/// In the same coordinate system as the query view. Directions point
/// away from the emitter. A rectangle emits on its U cross V side.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LightKind {
    Directional {
        direction: [f32; 3],
    },
    Point {
        position: [f32; 3],
    },
    /// Cone half-angles in radians, 0 <= inner < outer <= pi/2.
    Spot {
        position: [f32; 3],
        direction: [f32; 3],
        inner_angle: f32,
        outer_angle: f32,
    },
    /// Full edge vectors, not half extents. Skewed panels are allowed.
    Rectangle {
        center: [f32; 3],
        edge_u: [f32; 3],
        edge_v: [f32; 3],
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Light {
    pub kind: LightKind,
    /// Linear RGB. Normal irradiance for a directional emitter, radiant
    /// intensity for a point or spot, radiance for a panel.
    pub emission: [f32; 3],
    /// Positive proposal multiplier. It never scales the emitted RGB.
    pub importance: f32,
    /// World-space radius of a point or spot emitter. Zero is a delta.
    /// Emission remains radiant intensity. Analytic spheres are sampled
    /// by direct lighting only and are not camera-visible geometry.
    pub radius: f32,
    /// Optional smoothstep spotlight ramp in cosine space. The two values
    /// are the width from the outer cosine and a minimum intensity fraction.
    /// None retains the quadratic inner/outer cone response.
    pub smooth_spot: Option<[f32; 2]>,
}

impl Light {
    #[must_use]
    pub const fn new(kind: LightKind, emission: [f32; 3]) -> Self {
        Self {
            kind,
            emission,
            importance: 1.,
            radius: 0.,
            smooth_spot: None,
        }
    }

    pub(super) fn pack(self) -> Result<[[f32; 4]; 4]> {
        let rgb = Vec3::from(self.emission);
        if !rgb.is_finite()
            || rgb.min_element() < 0.
            || !self.importance.is_normal()
            || self.importance <= 0.
        {
            return Err(invalid("invalid light emission or importance"));
        }
        let magnitude = rgb.max_element() * self.importance;
        if rgb != Vec3::ZERO && (!rgb.max_element().is_normal() || !magnitude.is_normal()) {
            return Err(invalid("light weight outside normal float range"));
        }
        let unit = |v| {
            Vec3::from_array(v)
                .try_normalize()
                .ok_or_else(|| invalid("invalid light direction"))
        };
        let mut a = [0.; 4];
        let mut b = [0.; 4];
        if self.radius != 0.
            && (!matches!(self.kind, LightKind::Point { .. } | LightKind::Spot { .. })
                || self.radius < 0.
                || !(self.radius * self.radius).is_normal()
                || !(rgb / (std::f32::consts::PI * self.radius * self.radius)).is_finite())
        {
            return Err(invalid("invalid point or spot radius"));
        }
        let mut c = [self.radius, 0., 0., self.importance];
        if let Some([width, floor]) = self.smooth_spot {
            if !(matches!(self.kind, LightKind::Spot { .. })
                && 0. < width
                && width <= 2.
                && (0. ..=1.).contains(&floor))
            {
                return Err(invalid("invalid spotlight profile"));
            }
            c[1] = width;
            c[2] = floor;
        }
        let kind = match self.kind {
            LightKind::Directional { direction } => {
                a[..3].copy_from_slice(&unit(direction)?.to_array());
                0.
            }
            LightKind::Point { position } => {
                a[..3].copy_from_slice(&position);
                1.
            }
            LightKind::Spot {
                position,
                direction,
                inner_angle,
                outer_angle,
            } => {
                a = Vec3::from(position).extend(inner_angle.cos()).to_array();
                b = unit(direction)?
                    .extend(outer_angle.cos().max(0.))
                    .to_array();
                if !(inner_angle >= 0.
                    && inner_angle < outer_angle
                    && outer_angle <= std::f32::consts::FRAC_PI_2
                    && a[3] > b[3])
                {
                    return Err(invalid("invalid or indistinguishable spot cone angles"));
                }
                2.
            }
            LightKind::Rectangle {
                center,
                edge_u,
                edge_v,
            } => {
                let (u, v) = (Vec3::from(edge_u), Vec3::from(edge_v));
                let extent = u.abs() * 0.5 + v.abs() * 0.5;
                if !u.cross(v).length_squared().is_normal()
                    || !(Vec3::from(center).abs() + extent).is_finite()
                {
                    return Err(invalid("invalid light panel or area"));
                }
                a[..3].copy_from_slice(&center);
                b[..3].copy_from_slice(&edge_u);
                c[..3].copy_from_slice(&edge_v);
                3.
            }
        };
        if !a.iter().all(|v| v.is_finite()) {
            return Err(invalid("invalid light position"));
        }
        Ok([rgb.extend(kind).to_array(), a, b, c])
    }
}

/// Share one light list and its GPU distribution between views. The input order is preserved,
/// including zero-emission entries. Empty and all-black lists yield no draws.
pub struct GpuLights {
    pub(super) profiles: std::collections::BTreeMap<usize, super::IesProfile>,
    pub(super) base: Rc<LightSet>,
    pub(super) source: Vec<Light>,
    pub(super) extra: Sources,
}

/// Stable identities for the compact light keys. Analytic lights occupy the
/// prefix, active instances follow in draw order and sky patches come last.
#[derive(PartialEq, Eq)]
pub(super) struct EmitterKeys {
    pub analytic: u32,
    pub meshes: Vec<(u64, std::ops::Range<u32>)>,
}

pub(super) struct LightSet {
    pub keys: Rc<EmitterKeys>,
    pub sky_patches: bool,
    pub(super) refined_mesh_power: bool,
    /// Instance masks and compact emitter ranges for BSDF hits.
    pub mesh_ranges: Vec<[u32; 4]>,
    pub mesh_pages: u32,
    pub device: SamplingDevice,
    pub data: NativeTexture,
    pub distribution: OnceCell<NativeTexture>,
    pub active: u32,
    pub grid: std::cell::RefCell<Option<super::light_selection::GridCache>>,
    pub builds: std::cell::Cell<u64>,
}

impl GpuLights {
    pub(super) fn has_punctual_spots(&self) -> bool {
        self.source.iter().any(|light| {
            light.emission != [0.; 3]
                && matches!(light.kind, LightKind::Spot { .. })
                && light.radius == 0.
                && light.smooth_spot.is_none_or(|[_, floor]| floor == 0.)
        })
    }

    pub(super) fn distant_only(&self, set: &LightSet) -> bool {
        set.mesh_ranges.is_empty() && self.directional_analytics()
    }
    // This concerns the analytic prefix only. Mesh emitters and sky
    // patches keep their own sampling and visibility tests.
    pub(super) fn directional_analytics(&self) -> bool {
        self.profiles.is_empty()
            && self
                .source
                .iter()
                .all(|l| l.emission == [0.; 3] || matches!(l.kind, LightKind::Directional { .. }))
    }
    /// # Errors
    /// Invalid light, over 2^20 sources or upload failure.
    pub fn new(device: &SamplingDevice, lights: &[Light]) -> Result<Self> {
        if lights.len() > BLOCK * BLOCK {
            return Err(invalid("light distribution exceeds 2^20 entries"));
        }
        let active = lights.iter().filter(|l| l.emission != [0.; 3]).count();
        let width = active.clamp(1, BLOCK);
        let rows = active.max(1).div_ceil(BLOCK) * 5;
        let mut values = vec![[0.; 4]; width * rows];
        let mut live = 0;
        for (i, light) in lights.iter().enumerate() {
            let packed = light.pack()?;
            if light.emission == [0.; 3] {
                continue;
            }
            let base = live / BLOCK * 5 * width + live % BLOCK;
            for (row, v) in packed.into_iter().enumerate() {
                values[base + row * width] = v;
            }
            values[base + 4 * width][0] = (i + 1) as f32;
            live += 1;
        }
        let data = device.upload([width as u32, rows as u32], &values)?;
        Ok(Self {
            base: Rc::new(LightSet {
                keys: Rc::new(EmitterKeys {
                    analytic: active as u32,
                    meshes: Vec::new(),
                }),
                sky_patches: false,
                refined_mesh_power: false,
                mesh_ranges: Vec::new(),
                mesh_pages: 0,
                device: device.clone(),
                data,
                distribution: OnceCell::new(),
                grid: std::cell::RefCell::default(),
                builds: std::cell::Cell::default(),
                active: active as u32,
            }),
            source: lights.to_vec(),
            profiles: std::collections::BTreeMap::new(),
            extra: Sources::default(),
        })
    }
}
impl GpuLights {
    // A combined light table has its own distribution. Keep only the input
    // texels of the analytic table, invalidating weak history identities.
    pub(super) fn release_analytic_cache(&mut self) {
        if self.base.distribution.get().is_some() || self.base.grid.borrow().is_some() {
            self.base = Rc::new(LightSet {
                keys: Rc::clone(&self.base.keys),
                sky_patches: false,
                refined_mesh_power: false,
                mesh_ranges: Vec::new(),
                mesh_pages: 0,
                device: self.base.device.clone(),
                data: self.base.data.clone(),
                active: self.base.active,
                distribution: OnceCell::new(),
                grid: std::cell::RefCell::default(),
                builds: std::cell::Cell::default(),
            });
        }
    }
}
impl LightSet {
    pub(super) fn table_capacity(&self) -> u32 {
        self.active.max(1).next_power_of_two()
    }
    pub(super) fn light_table(&self) -> Result<&NativeTexture> {
        if let Some(distribution) = self.distribution.get() {
            return Ok(distribution);
        }
        let distribution = light_distribution::build(self, None, &[])?;
        Ok(self.distribution.get_or_init(|| distribution))
    }
}
impl GpuLights {
    /// Reuse unchanged lists. Build replacements before publishing so a
    /// failed edit leaves the previous list and distribution paired.
    /// # Errors
    /// Same as [`Self::new`].
    pub fn update(&mut self, lights: &[Light]) -> Result<bool> {
        if self.source == lights {
            return Ok(false);
        }
        let next = Self::new(&self.base.device, lights)?;
        if let Some(old) = self.base.distribution.get()
            && self.base.table_capacity() == next.base.table_capacity()
        {
            let live = |l: &&Light| l.emission != [0.; 3];
            let mut before = self.source.iter().filter(live);
            let mut after = lights.iter().filter(live);
            let mut dirty = Vec::new();
            for block in 0..(next.base.table_capacity() as usize).div_ceil(BLOCK) {
                let mut changed = false;
                for _ in 0..BLOCK {
                    changed |= before.next() != after.next();
                }
                if changed {
                    dirty.push(block);
                }
            }
            let distribution = if dirty.is_empty() {
                old.clone()
            } else {
                light_distribution::build(&next.base, Some(old), &dirty)?
            };
            next.base.distribution.get_or_init(|| distribution);
        }
        self.base = next.base;
        self.source = next.source;
        self.profiles.retain(|&i, _| {
            matches!(
                self.source.get(i).map(|l| l.kind),
                Some(LightKind::Point { .. })
            )
        });
        self.extra.invalidate();
        Ok(true)
    }
}

impl GpuLights {
    /// Number of actual grid submissions for the current light table.
    #[must_use]
    pub fn grid_builds(&self) -> u64 {
        self.extra
            .prepared
            .borrow()
            .as_ref()
            .map_or_else(|| self.base.builds.get(), |(_, s)| s.builds.get())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn malformed_lights_are_rejected_before_upload() {
        let valid = Light::new(LightKind::Point { position: [0.; 3] }, [1.; 3]);
        assert!(valid.pack().is_ok());
        for bad in [-1., f32::NAN, f32::INFINITY] {
            assert!(
                Light {
                    emission: [1., bad, 1.],
                    ..valid
                }
                .pack()
                .is_err()
            );
            assert!(
                Light {
                    radius: bad,
                    ..valid
                }
                .pack()
                .is_err()
            );
            assert!(
                Light {
                    importance: bad,
                    ..valid
                }
                .pack()
                .is_err()
            );
        }
        assert!(
            Light {
                importance: 0.,
                ..valid
            }
            .pack()
            .is_err()
        );
        for kind in [
            LightKind::Directional { direction: [0.; 3] },
            LightKind::Point {
                position: [f32::NAN; 3],
            },
            LightKind::Rectangle {
                center: [0.; 3],
                edge_u: [1.; 3],
                edge_v: [2.; 3],
            },
            LightKind::Spot {
                position: [0.; 3],
                direction: [1.; 3],
                inner_angle: 0.1,
                outer_angle: 0.1,
            },
        ] {
            assert!(Light { kind, ..valid }.pack().is_err());
        }
    }
}
