//! Only accumulate raw coverage across identical opaque scenes. This
//! deliberately excludes the jittered camera rows and ocean phase. A tilted
//! camera needs a clip-space water plane even when the camera is stationary.
use super::super::aa::Coverage;
use super::{Atlas, Frame, Mat4, NativeTexture, Rc};
use rustc_hash::FxHasher;
use std::hash::{Hash, Hasher};

#[test]
fn a_wire_in_front_of_water_can_be_below_the_horizon_and_above_the_waves() {
    let eye = glam::Vec3::new(0., 2., 0.);
    let camera = glam::camera::rh::proj::directx::perspective(1.0, 1., 0.1, 100.)
        * Mat4::from_translation(-eye);
    let mask = water_plane(camera, 0.);
    for (y, expected) in [(1., true), (-1., false)] {
        let p = camera * glam::vec4(0., y, -10., 1.);
        assert!(p.y < 0.);
        assert_eq!(mask.dot(p / p.w) > 0., expected);
    }
}

fn image(key: &mut FxHasher, t: &NativeTexture) {
    Rc::as_ptr(&t.state).hash(key);
    t.state.content_version.get().hash(key);
}

fn water_plane(projection: Mat4, level: f32) -> glam::Vec4 {
    let inverse = projection.inverse();
    inverse.row(1) - level * inverse.row(3)
}

impl Frame<'_> {
    pub(super) fn coverage(
        &self,
        atlas: &Atlas,
        projection: Mat4,
        ocean: super::Ocean,
    ) -> Option<Coverage> {
        let mut key = FxHasher::default();
        let header = &self.table[0];
        key.write(bytemuck::bytes_of(&projection.to_cols_array()));
        key.write(bytemuck::cast_slice(&header[4..8]));
        key.write(bytemuck::cast_slice(&header[12..95]));
        // 98..101 contains the same jitter as the camera in 0..4.
        key.write(bytemuck::cast_slice(&header[96..98]));
        key.write(bytemuck::cast_slice(&header[101..]));
        key.write(bytemuck::cast_slice(&self.table[1..]));
        image(&mut key, self.sky);
        if let Some(map) = self.irradiance {
            image(&mut key, map);
        }
        image(&mut key, &atlas.image);
        for (_, segment) in &atlas.segments {
            image(&mut key, &segment.image);
        }
        for d in &self.draws {
            if d.stream.is_some() {
                return None;
            }
            d.motion_id.hash(&mut key);
            d.index.hash(&mut key);
            d.atlas.hash(&mut key);
            match &d.mesh.geometry {
                super::super::Geometry::Fixed(g) => Rc::as_ptr(g).hash(&mut key),
                #[cfg(any(feature = "dx12", feature = "vulkan"))]
                super::super::Geometry::Streamed(_) => return None,
            }
            key.write(bytemuck::bytes_of(&d.model.to_cols_array()));
        }
        let plane = if self.sea.is_some() && header[12][1] > ocean.level {
            key.write(bytemuck::bytes_of(&[
                ocean.level,
                ocean.wind_speed,
                ocean.choppiness,
                ocean.fetch,
            ]));
            key.write(bytemuck::cast_slice(&ocean.wakes));
            water_plane(self.camera, ocean.level).to_array()
        } else {
            [0., 0., 0., 1.]
        };
        Some(Coverage {
            signature: key.finish(),
            plane,
            time: ocean.time,
        })
    }
}
