//! A second, camera-only film on the resident scene. Its trace grid may
//! be smaller than the film, but its ray differentials and addresses may not.
use super::super::{PrimaryCamera, PrimaryLayout, TransportMode, TransportSettings, transport};
use super::{
    GpuLights, GpuReferenceTracer, GpuVisibility, NativeSubmission, NativeTexture, QueryView,
    ReferenceSettings, Result, invalid,
};
use std::rc::{Rc, Weak};

pub(in crate::native::scene3d) struct ReferenceWindow {
    camera: GpuVisibility,
    tracer: GpuReferenceTracer,
    origin: [u32; 2],
    owner: Weak<()>,
    serial: u64,
}

impl ReferenceWindow {
    pub(in crate::native::scene3d) fn new(
        scene: &QueryView,
        live: &GpuVisibility,
        view_projection: glam::Mat4,
        origin: [u32; 2],
        size: [u32; 2],
    ) -> Result<Self> {
        let (device, film) = live.extent();
        if !live.matches_scene(scene) || !contains(film, origin, size) {
            return Err(invalid("reference region is outside the submitted frame"));
        }
        let mut camera = GpuVisibility::for_view(device, film, PrimaryLayout::Camera)?;
        camera.publish(
            scene,
            PrimaryCamera {
                view_projection,
                ..Default::default()
            },
            false,
        );
        Ok(Self {
            camera,
            tracer: GpuReferenceTracer::with_extent(device, size)?,
            origin,
            owner: Rc::downgrade(&live.stream),
            serial: live.serial,
        })
    }

    pub(in crate::native::scene3d) fn validate(&self, live: &GpuVisibility) -> Result<()> {
        if self.serial != live.serial || !self.owner.ptr_eq(&Rc::downgrade(&live.stream)) {
            return Err(invalid(
                "reference frame changed; start another accumulation",
            ));
        }
        Ok(())
    }

    pub(in crate::native::scene3d) fn sample(
        &mut self,
        scene: &QueryView,
        live: &GpuVisibility,
        lights: &GpuLights,
        bounces: u32,
        index: u32,
    ) -> Result<(NativeSubmission, &NativeTexture)> {
        self.validate(live)?;
        // Exactly one sample means zero block bits. Address 'frame' then
        // enumerates the net index without changing the scramble or budget.
        let job = self.tracer.integrate(
            scene,
            &self.camera,
            lights,
            transport::Inputs {
                frame_seeds: None,
                settings: TransportSettings {
                    mode: TransportMode::Reference,
                    frame: index,
                    rays: ReferenceSettings {
                        samples: 1,
                        max_bounces: bounces,
                        ..Default::default()
                    },
                },
            },
            Some((live, self.origin)),
        )?;
        let image = self
            .tracer
            .output()
            .ok_or_else(|| invalid("reference produced no image"))?;
        Ok((job, image))
    }
}

fn contains(film: [u32; 2], origin: [u32; 2], size: [u32; 2]) -> bool {
    (0..2).all(|i| size[i] > 0 && size[i] <= film[i] && origin[i] <= film[i] - size[i])
}

#[cfg(test)]
mod tests {
    use super::contains;
    #[test]
    fn reference_window_bounds_are_half_open() {
        assert!(contains([35, 19], [0, 0], [35, 19]));
        assert!(contains([35, 19], [34, 18], [1, 1]));
        assert!(!contains([35, 19], [34, 18], [2, 1]));
        assert!(!contains([35, 19], [0, 0], [35, 0]));
        assert!(!contains([35, 19], [0, u32::MAX], [1, 8]));
        assert!(!contains([35, 19], [1, 2], [u32::MAX, 8]));
    }
}
