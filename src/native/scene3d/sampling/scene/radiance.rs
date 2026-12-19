//! A camera-local indirect diffuse cache. Only measured samples train it.
//! The descriptor lease also pins the exact previous visibility used for
//! disocclusion checks. Switching light sets invalidates all predictions.
use super::{GpuVisibility, Result, invalid, light::LightSet};
use crate::native::runtime::reconstruction::{Parameters, Pass, Session};
use crate::{NativeError, NativeShaderBatch, NativeSubmission, NativeTexture};
use std::rc::{Rc, Weak};

#[derive(Default, Clone, Copy, Debug, PartialEq)]
pub enum RadianceCache {
    #[default]
    Native,
    Sharc,
    /// Half extent of the learning volume, centred on the world origin.
    Nrc {
        extent: f32,
    },
}
impl RadianceCache {
    /// Percentage of the viewport pixels selected for NRC training.
    pub const DEFAULT_NRC_TRAINING_PERCENT: f32 = 2.;

    /// Preserve the aspect ratio by applying the square root of the area
    /// fraction to each axis. Round to the nearest pixel, at least one per axis.
    ///
    /// # Errors
    /// Rejects empty frames and percentages outside (0, 100].
    pub fn nrc_training_grid(percent: f32, frame: [u32; 2]) -> Result<[u32; 2]> {
        if !(percent > 0. && percent <= 100.) || frame.contains(&0) {
            return Err(invalid(
                "NRC training percentage must be in (0, 100] with a nonempty frame",
            ));
        }
        let scale = (f64::from(percent) / 100.).sqrt();
        Ok(frame.map(|axis| ((f64::from(axis) * scale).round() as u32).max(1)))
    }
}

#[test]
fn nrc_training_percent_controls_pixel_area() {
    let grid = RadianceCache::nrc_training_grid;
    for (frame, expected) in [
        ([1920, 1080], [272, 153]),
        ([2560, 1440], [362, 204]),
        ([3840, 2160], [543, 305]),
        ([1080, 1920], [153, 272]),
        ([1, 1], [1, 1]),
        ([13, 9], [2, 1]),
    ] {
        assert_eq!(grid(2., frame).unwrap(), expected);
        assert_eq!(grid(100., frame).unwrap(), frame);
        assert_eq!(grid(0.000001, frame).unwrap(), [1, 1]);
    }
    assert_eq!(grid(25., [320, 180]).unwrap(), [160, 90]);
    for invalid in [-1., 0., 100.1, f32::INFINITY, f32::NAN] {
        assert!(grid(invalid, [320, 180]).is_err());
    }
    assert!(grid(2., [0, 180]).is_err());
    assert!(grid(2., [320, 0]).is_err());
}

pub(super) struct History {
    pub prediction: NativeTexture,
    pub hits: NativeTexture,
    pub frame: u32,
    pub age: u32,
    pub view: glam::Mat4,
    geometry: Weak<()>,
    serial: u64,
    stream: Weak<()>,
    lights: Weak<LightSet>,
    session: Rc<Session>,
}
// The SDK first needs nine actual updates to establish an estimate.
// Changes to geometry always override the requested interval.
const fn update_due(updates: u32, age: u32, interval: u32, changed: bool) -> bool {
    changed || updates < 9 || age + 1 >= interval
}
#[test]
fn cadence_counts_only_actual_training_and_rejects_changed_geometry() {
    assert!(update_due(8, 0, 8, false));
    assert!(!update_due(9, 0, 4, false));
    assert!(update_due(9, 1, 4, true));
    assert!(update_due(9, 3, 4, false));
    assert!(update_due(10, 0, 1, false));
}
impl History {
    pub fn changed(&self, primary: &GpuVisibility) -> bool {
        primary
            .snapshot()
            .is_none_or(|(_, id)| !id.ptr_eq(&self.geometry))
    }
    pub fn due(&self, primary: &GpuVisibility, interval: u32) -> bool {
        update_due(self.frame, self.age, interval, self.changed(primary))
    }
    pub const fn reuse(&mut self, primary: &GpuVisibility) {
        self.serial = primary.serial;
        self.age += 1;
    }
    pub fn valid(&self, primary: &GpuVisibility, lights: &Rc<LightSet>) -> bool {
        self.stream.ptr_eq(&Rc::downgrade(&primary.stream))
            && self.serial.wrapping_add(1) == primary.serial
            && self.lights.ptr_eq(&Rc::downgrade(lights))
    }
    pub fn new(
        primary: &GpuVisibility,
        lights: &Rc<LightSet>,
        mode: RadianceCache,
        percent: f32,
    ) -> Result<Self> {
        let (device, size) = primary.extent();
        let (neural, extent) = match mode {
            RadianceCache::Native => return Err(invalid("native mode has no cache")),
            RadianceCache::Nrc { extent } if extent.is_finite() && extent > 0. => (true, extent),
            RadianceCache::Nrc { .. } => return Err(invalid("invalid NRC bounds")),
            RadianceCache::Sharc => (false, 1.),
        };
        let training = if neural {
            RadianceCache::nrc_training_grid(percent, size)?
        } else {
            [0; 2]
        };
        let session = Session::cache(&device.context, size, neural, extent, training)
            .ok_or_else(|| invalid("unavailable radiance cache SDK, bridge ABI 2 or device"))?;
        Ok(Self {
            prediction: super::super::resident::texture(device, size)?,
            hits: primary.hits().clone(),
            frame: 0,
            age: 0,
            view: glam::Mat4::IDENTITY,
            geometry: Weak::new(),
            serial: primary.serial,
            stream: Rc::downgrade(&primary.stream),
            lights: Rc::downgrade(lights),
            session,
        })
    }
    pub fn update(
        &mut self,
        primary: &GpuVisibility,
        training: &NativeTexture,
    ) -> Result<NativeSubmission> {
        let mut b = NativeShaderBatch::new(&primary.extent().0.context);
        let images = [
            b.import_texture(primary.hits())?,
            b.import_texture(training)?,
            b.overwrite_texture(&self.prediction)?,
        ]
        .map(|t| t.0);
        b.batch
            .reconstruct(Pass {
                session: Rc::clone(&self.session),
                images: Box::new(images),
                params: Parameters::Cache {
                    index: self.frame,
                    origin: {
                        let [x, y, z, _] = primary.ray_origin()?;
                        [x, y, z]
                    },
                },
            })
            .map_err(NativeError::Recording)?;
        let job = b.submit()?;
        self.session.end().map_err(NativeError::Recording)?;
        self.hits = primary.hits().clone();
        self.serial = primary.serial;
        (self.view, self.geometry) = primary
            .snapshot()
            .ok_or_else(|| invalid("missing training camera"))?;
        self.age = 0;
        self.frame = self.frame.saturating_add(1);
        Ok(job)
    }
}
