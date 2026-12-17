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
pub(super) struct History {
    pub prediction: NativeTexture,
    pub hits: NativeTexture,
    pub frame: u32,
    serial: u64,
    stream: Weak<()>,
    lights: Weak<LightSet>,
    session: Rc<Session>,
}
impl History {
    pub fn valid(&self, primary: &GpuVisibility, lights: &Rc<LightSet>) -> bool {
        self.stream.ptr_eq(&Rc::downgrade(&primary.stream))
            && self.serial.wrapping_add(1) == primary.serial
            && self.lights.ptr_eq(&Rc::downgrade(lights))
    }
    pub fn new(
        primary: &GpuVisibility,
        lights: &Rc<LightSet>,
        mode: RadianceCache,
    ) -> Result<Self> {
        let (device, size) = primary.extent();
        let (neural, extent) = match mode {
            RadianceCache::Native => return Err(invalid("native mode has no cache")),
            RadianceCache::Nrc { extent } if extent.is_finite() && extent > 0. => (true, extent),
            RadianceCache::Nrc { .. } => return Err(invalid("invalid NRC bounds")),
            RadianceCache::Sharc => (false, 1.),
        };
        let session = Session::cache(&device.context, size, neural, extent)
            .ok_or_else(|| invalid("unavailable radiance cache SDK or device"))?;
        Ok(Self {
            prediction: super::super::resident::texture(device, size)?,
            hits: primary.hits().clone(),
            frame: 0,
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
        self.frame = self.frame.saturating_add(1);
        Ok(job)
    }
}
