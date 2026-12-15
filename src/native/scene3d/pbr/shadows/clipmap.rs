//! Nested light-space squares. The coarsest covers the whole caster
//! domain. Moving the camera changes the sample lattice only at texel
//! boundaries. Rotation alone does not move it.
use super::{Layout, Mat4, NativeError, Row, Vec3, invalid};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipmaps_are_nested_world_locked_and_cover_the_domain() {
        let layout = Layout {
            tile: 1024,
            edge: 4096,
            grid: 4,
            interval: Some((0.1, 2048.)),
            paged: true,
        };
        let sun = Mat4::from_scale(Vec3::new(1. / 1024., 1. / 1024., 1. / 2048.));
        let build = |eye| {
            let mut h = [[0.; 4]; super::super::super::WIDTH];
            let maps = layout.clipmaps(&mut h, sun, eye, 16.).unwrap();
            assert_eq!(h[91], [1. / 64., 1. / 16., 0.25, 1.]);
            assert_eq!(h[16][3], 2.);
            assert_eq!(maps[3], sun);
            for pair in maps.windows(2) {
                let next = pair[1] * pair[0].inverse();
                for x in [-1., 1.] {
                    for y in [-1., 1.] {
                        let p = next.transform_point3(Vec3::new(x, y, 0.5));
                        assert!(p.x.abs() <= 1.00001 && p.y.abs() <= 1.00001);
                        assert_eq!(p.z, 0.5);
                    }
                }
            }
            maps
        };
        let a = build(Vec3::ZERO);
        assert_eq!(a, build(Vec3::X * 0.005));
        assert_ne!(a[0], build(Vec3::X)[0]);
        build(Vec3::new(-1000., 990., 1.));
        build(Vec3::new(2000., -2100., 1.));
    }
}

impl Layout {
    pub(super) fn clipmaps(
        self,
        h: &mut Row,
        light: Mat4,
        eye: Vec3,
        radius: f32,
    ) -> Result<Vec<Mat4>, NativeError> {
        let center = light.transform_point3(eye);
        let span = radius * light.row(0).truncate().length();
        if !center.is_finite() || !span.is_finite() || span <= 0. {
            return Err(invalid("invalid directional clipmap scale"));
        }
        // Distribute whole octaves over the four available projections.
        // Storing powers of two keeps adjacent texel lattices commensurate.
        let octaves = (-span.log2()).round().clamp(3., 15.) as i32;
        h[16][3] = 2.;
        let mut maps = Vec::with_capacity(4);
        for i in 0..4 {
            let level = (octaves * (3 - i as i32) + 1) / 3;
            let fraction = 2f32.powi(-level);
            let texel = 2. * fraction / self.tile as f32;
            let snap = |c: f32| ((c / texel).round() * texel).clamp(fraction - 1., 1. - fraction);
            let xy = Vec3::new(snap(center.x), snap(center.y), 0.);
            let scale = Vec3::new(1. / fraction, 1. / fraction, 1.);
            let matrix = Mat4::from_scale(scale) * Mat4::from_translation(-xy) * light;
            if !matrix.is_finite() {
                return Err(invalid("directional clipmap overflow"));
            }
            h[91][i] = fraction;
            h[17 + i * 4..21 + i * 4].copy_from_slice(&matrix.to_cols_array_2d());
            maps.push(matrix);
        }
        Ok(maps)
    }
}
