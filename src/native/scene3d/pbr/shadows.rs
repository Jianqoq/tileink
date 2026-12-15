//! World-space light projections and atlas storage have a separate budget
//! from the camera. Resizing a viewport must not change texel density.
use super::{Illumination, Light, Mat4, NativeError, Row, View, invalid};
use glam::Vec3;
mod cache;
mod clipmap;
#[cfg(any(feature = "dx12", feature = "vulkan"))]
pub(super) mod demand;
mod pages;
pub(super) use cache::Snapshot;
pub(super) use pages::Residency;

#[derive(Debug, Copy, Clone, PartialEq)]
pub struct ShadowSettings {
    /// Requested edge in texels of one directional split or local cube face.
    pub resolution: u32,
    /// Hard upper bound per atlas axis, also clamped to the device limit.
    pub atlas_limit: u32,
    /// Fraction of each split reserved for interpolation with its neighbour.
    pub transition: f32,
    /// Preferred camera depth to keep ahead of the first cascade blend, in
    /// world units. Zero uses automatic splits. Limited by the next cascade.
    pub focus_distance: f32,
    /// Nonzero selects four nested directional clipmaps instead of
    /// view-depth splits when cascades are enabled. Requested half-width
    /// of the finest map in world units, rounded to an octave of the light.
    pub clipmap_radius: f32,
    /// Angular radius in radians. Zero selects fixed tent PCF.
    pub angular_radius: f32,
    /// Directional shadow-map rays per opaque or water receiver (1..=16).
    /// Zero selects PCSS. A point sun always uses the contact filter.
    pub smrt_rays: u8,
    /// World-space length of the optional contact visibility ray.
    pub contact_length: f32,
    /// Add sparse high-resolution directional pages over full-coverage
    /// parent projections. Pages share the atlas limit with local faces.
    pub virtual_pages: bool,
    /// Prefer an 8x8 receiver grid where the atlas supports a packed directory.
    pub fine_pages: bool,
    /// Show the selected split and transition band on receiving surfaces.
    pub show_splits: bool,
}

impl Default for ShadowSettings {
    fn default() -> Self {
        Self {
            resolution: 1024,
            atlas_limit: 4096,
            transition: 0.12,
            focus_distance: 0.,
            clipmap_radius: 0.,
            angular_radius: 0.00465,
            smrt_rays: 0,
            contact_length: 0.,
            virtual_pages: false,
            fine_pages: false,
            show_splits: false,
        }
    }
}

impl ShadowSettings {
    #[must_use]
    pub fn valid(self) -> bool {
        (128..=8192).contains(&self.resolution)
            && self.resolution.is_power_of_two()
            && (512..=16384).contains(&self.atlas_limit)
            && self.atlas_limit.is_power_of_two()
            && (0.0..=0.4).contains(&self.transition)
            && self.focus_distance.is_finite()
            && self.focus_distance >= 0.
            && self.clipmap_radius.is_finite()
            && self.clipmap_radius >= 0.
            && self.smrt_rays <= 16
            && (0.0..=0.15).contains(&self.angular_radius)
            && self.contact_length.is_finite()
            && self.contact_length >= 0.
    }
    fn tile(self, grid: u32, limit: u32) -> Result<u32, NativeError> {
        if !self.valid() {
            return Err(invalid("invalid shadow quality settings"));
        }
        let edge = self.resolution.min(self.atlas_limit.min(limit) / grid);
        if edge < 32 {
            return Err(invalid("shadow atlas too small"));
        }
        Ok(edge)
    }
}

#[derive(Clone, Copy)]
pub(super) struct Layout {
    pub tile: u32,
    pub edge: u32,
    pub grid: u32,
    interval: Option<(f32, f32)>,
    paged: bool,
}

impl Illumination<'_> {
    pub(super) fn layout(&self, view: View, limit: u32) -> Result<Layout, NativeError> {
        if self.lights.len() > 16 {
            return Err(invalid("at most sixteen additional lights"));
        }
        let interval = self.primary.shadow.filter(|_| self.cascades).and_then(|s| {
            let center = -view.camera.transform_point3(s.center).z;
            let near = view.near.max(center - s.radius);
            let far = view.far.min(center + s.radius);
            (far > near).then_some((near, far))
        });
        let local = if self.local_shadows && self.primary.shadow.is_some() {
            self.lights
                .iter()
                .filter(|l| !matches!(l, Light::Directional { .. }))
                .count()
        } else {
            0
        };
        let faces = if interval.is_some() { 4 } else { 1 } + local * 6;
        let grid = (faces as f32).sqrt().ceil() as u32;
        let tile = self.quality.tile(grid, limit)?;
        // Reserve one coarse tile per projection. The remaining slots are
        // shared across all directional splits, even with punctual lights.
        let (grid, tile, paged) = if self.quality.virtual_pages && self.primary.shadow.is_some() {
            let target = ((faces + if interval.is_some() { 12 } else { 8 }) as f32)
                .sqrt()
                .ceil() as u32;
            let physical = self
                .quality
                .resolution
                .min(self.quality.atlas_limit.min(limit) / target)
                & !7;
            if physical >= 128 && physical * (if physical >= 208 { 3 } else { 2 }) > tile {
                (target, physical, true)
            } else {
                (grid, tile, false)
            }
        } else {
            (grid, tile, false)
        };
        Ok(Layout {
            tile,
            edge: tile * grid,
            paged,
            grid,
            interval,
        })
    }
}

impl Layout {
    pub(super) fn splits(
        self,
        header: &mut Row,
        view: View,
        viewport: [u32; 2],
        shadow: Mat4,
        options: ShadowSettings,
    ) -> Result<Vec<Mat4>, NativeError> {
        header[91] = [1.; 4];
        header[92] = [
            self.tile as f32,
            options.angular_radius.tan(),
            options.contact_length,
            f32::from(options.show_splits),
        ];
        let Some((near, far)) = self.interval else {
            return Ok(vec![shadow]);
        };
        header[16][3] = 1.;
        header[34] = (-view.camera.row(2)).to_array();
        let camera = view.camera.inverse();
        if options.clipmap_radius > 0. {
            header[33] = [far; 4];
            header[93] = [options.transition; 4];
            return self.clipmaps(
                header,
                shadow,
                camera.w_axis.truncate(),
                options.clipmap_radius,
            );
        }
        let sy = (view.vertical_fov * 0.5).tan();
        let sx = sy * viewport[0] as f32 / viewport[1] as f32;
        let slope2 = sx * sx + sy * sy;
        let mut splits = Vec::with_capacity(4);
        let mut start = near;
        let mut previous = near;
        // A fixed linear share gives the first split 8.75% of the entire
        // scene, even with the camera just metres from a receiver. In a
        // deep view, grow coverage by five per split instead. This bounds
        // adjacent density changes without wasting a cascade at the near
        // clip. Blend over one octave to keep moving splits continuous.
        let range = far / near;
        let max_ratio = 5.0_f32.powi(4);
        let wide = (range / max_ratio - 1.).clamp(0., 1.);
        let mut ends = std::array::from_fn::<_, 4, _>(|i| {
            let t = (i + 1) as f32 / 4.;
            if i == 3 {
                far
            } else {
                let practical = 0.65 * near * range.powf(t) + 0.35 * (near + (far - near) * t);
                let geometric = far / max_ratio.powf(1. - t);
                practical * (1. - wide) + geometric * wide
            }
        });
        // Follow cameras can place the subject just outside the finest
        // cascade. Solve end - transition * (end - near) = focus and keep
        // at least half of the next interval. Never push later cuts out.
        if options.focus_distance > near {
            let requested = near + (options.focus_distance - near) / (1. - options.transition);
            ends[0] = requested.clamp(ends[0], ends[0].midpoint(ends[1]));
        }
        for (i, end) in ends.into_iter().enumerate() {
            let blend = (end - previous) * options.transition;
            header[33][i] = end;
            header[93][i] = blend;
            // Enclose the frustum slice in an orientation-independent sphere.
            // Both ends are equidistant unless the far plane alone dominates.
            let z = (start.midpoint(end) * (1. + slope2)).min(end);
            let radius = ((end - z).powi(2) + end * end * slope2).sqrt();
            let center = shadow.transform_point3(camera.transform_point3(Vec3::NEG_Z * z));
            let fraction =
                (shadow.row(0).truncate().length() * radius / (1. - 6. / self.tile as f32)).min(1.);
            if !(fraction > 0. && center.is_finite()) {
                return Err(invalid("shadow cascade overflow"));
            }
            // Snap in light space, using the actual tile, including when
            // additional cube faces force a smaller tile within the budget.
            let texel = 2. * fraction / self.tile as f32;
            let snap = |v: f32| (v.clamp(fraction - 1., 1. - fraction) / texel).round() * texel;
            let matrix = Mat4::from_scale(Vec3::new(fraction.recip(), fraction.recip(), 1.))
                * Mat4::from_translation(Vec3::new(-snap(center.x), -snap(center.y), 0.))
                * shadow;
            if !matrix.is_finite() {
                return Err(invalid("shadow cascade overflow"));
            }
            header[91][i] = fraction;
            let offset = 17 + 4 * i;
            header[offset..offset + 4].copy_from_slice(&matrix.to_cols_array_2d());
            splits.push(matrix);
            start = end - blend;
            previous = end;
        }
        Ok(splits)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wide_depth_ranges_keep_two_cascades_inside_the_near_field() {
        let layout = Layout {
            tile: 1024,
            edge: 4096,
            grid: 4,
            interval: Some((0.04, 1250.)),
            paged: true,
        };
        let mut h = [[0.; 4]; super::super::WIDTH];
        let view = View {
            camera: Mat4::IDENTITY,
            ..Default::default()
        };
        layout
            .splits(
                &mut h,
                view,
                [1920, 1080],
                Mat4::from_scale(Vec3::splat(1. / 1250.)),
                ShadowSettings::default(),
            )
            .unwrap();
        // Extending the far plane to encompass a large landscape must not
        // force the entire harbour into a single 100+ metre cascade.
        assert!(h[33][0] <= 12. && h[33][1] <= 55., "{:?}", h[33]);
        assert_eq!(h[33][3], 1250.);
        assert!(h[33].windows(2).all(|pair| pair[0] < pair[1]));
    }
    #[test]
    fn focused_cascade_covers_the_subject_without_moving_the_next_splits() {
        let cuts = |focus_distance| {
            let layout = Layout {
                tile: 1024,
                edge: 4096,
                grid: 4,
                interval: Some((0.04, 1250.)),
                paged: true,
            };
            let mut h = [[0.; 4]; super::super::WIDTH];
            let settings = ShadowSettings {
                focus_distance,
                ..Default::default()
            };
            layout
                .splits(
                    &mut h,
                    View::default(),
                    [1920, 1080],
                    Mat4::from_scale(Vec3::splat(1. / 1250.)),
                    settings,
                )
                .unwrap();
            (h[33], h[93])
        };
        let (ordinary, _) = cuts(0.);
        let (focused, blend) = cuts(15.);
        assert!(focused[0] - blend[0] >= 15. - 1e-5);
        assert_eq!(ordinary[1..], focused[1..]);
        assert_eq!(cuts(1.).0, ordinary);
        let (saturated, _) = cuts(f32::MAX);
        assert!(saturated[0] <= ordinary[0].midpoint(ordinary[1]));
        assert!(saturated.windows(2).all(|s| s[0] < s[1]));
    }

    #[test]
    fn bounded_sun_disk_samples_and_clipmap_extent() {
        let mut q = ShadowSettings::default();
        for rays in [0, 1, 4, 8, 16] {
            q.smrt_rays = rays;
            assert!(q.valid());
        }
        q.smrt_rays = 17;
        assert!(!q.valid());
        q.smrt_rays = 0;
        for radius in [f32::NAN, -1., f32::INFINITY] {
            q.clipmap_radius = radius;
            assert!(!q.valid());
        }
    }
    #[test]
    fn budget_limits_faces_independently_of_the_camera() {
        let mut q = ShadowSettings::default();
        assert_eq!(q.tile(2, 8192).unwrap(), 1024);
        q.resolution = 2048;
        assert_eq!(q.tile(2, 8192).unwrap(), 2048);
        assert_eq!(q.tile(4, 4096).unwrap(), 1024);
        assert_eq!(q.tile(4, 2048).unwrap(), 512);
        for focus_distance in [-1., f32::INFINITY, f32::NAN] {
            assert!(
                !ShadowSettings {
                    focus_distance,
                    ..q
                }
                .valid()
            );
        }
        q.transition = f32::NAN;
        assert!(q.tile(2, 4096).is_err());
    }
    #[test]
    fn overlap_is_covered_by_both_projections_and_subtexel_motion_is_stable() {
        let layout = Layout {
            tile: 1024,
            edge: 2048,
            grid: 2,
            interval: Some((1., 40.)),
            paged: false,
        };
        let mut h = [[0.; 4]; super::super::WIDTH];
        let mut v = View {
            camera: Mat4::IDENTITY,
            ..Default::default()
        };
        let light = Mat4::from_scale(Vec3::splat(0.01));
        let a = layout
            .splits(&mut h, v, [1600, 900], light, ShadowSettings::default())
            .unwrap();
        for i in 0..3 {
            for z in [h[33][i] - h[93][i], h[33][i]] {
                let y = (0.5 * v.vertical_fov).tan() * z;
                for m in &a[i..=i + 1] {
                    let p = m.transform_point3(Vec3::new(y * 16. / 9., y, -z));
                    assert!(p.x.abs() <= 1. && p.y.abs() <= 1.);
                }
            }
        }
        v.camera = Mat4::from_translation(Vec3::X * 0.00001);
        assert_eq!(
            a,
            layout
                .splits(&mut h, v, [800, 450], light, ShadowSettings::default())
                .unwrap()
        );
    }
}

#[cfg(test)]
#[test]
fn page_budget_preserves_parents_and_has_a_small_atlas_fallback() -> Result<(), NativeError> {
    use crate::scene3d::{Lighting, ShadowMap};
    let ctx = crate::scene3d::lifetime_tests::context()?;
    let sky = ctx.create_texture(1, 1)?;
    let mut lighting = Lighting::new(&sky);
    lighting.shadow = Some(ShadowMap {
        center: Vec3::ZERO,
        radius: 12.,
        bias: 0.001,
    });
    let mut rig = Illumination::from(lighting);
    rig.cascades = true;
    rig.quality.resolution = 2048;
    let v = View::default();
    let base = rig.layout(v, 4096)?;
    assert!(!base.paged);
    rig.quality.virtual_pages = true;
    let sparse = rig.layout(v, 4096)?;
    assert!(sparse.paged);
    assert_eq!(sparse.edge, base.edge);
    assert!(sparse.inner() * 4 > base.tile);
    let mut header = [[0.; 4]; super::WIDTH];
    let matrix = Mat4::from_scale(Vec3::splat(0.083));
    let projection = rig
        .encode(
            &mut header,
            v,
            [640, 480],
            matrix,
            sparse,
            (&[0; 256], &mut Residency::default()),
        )?
        .unwrap();
    assert!(projection.clip.len() > 4);
    assert!(projection.clip.len() <= 16);
    for (i, p) in projection.clip[..4].iter().enumerate() {
        assert_eq!(p.to_cols_array_2d(), header[17 + i * 4..21 + i * 4]);
    }
    assert!(!rig.layout(v, 512)?.paged);
    Ok(())
}

#[cfg(all(test, any(feature = "dx12", feature = "vulkan")))]
mod sampling_tests;
