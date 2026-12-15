//! Small, asynchronous rigid-body feedback. The existing water submission
//! owns the copy. Retiring it publishes only four samples, never a whole
//! displacement map. Old submissions cannot overwrite a newer result.
use super::{Field, Ocean};
use crate::native::{
    runtime::compute::{ResourceId, TextureCopy},
    scene3d::Renderer3D,
};
use crate::{NativeError, NativeShaderBatch};
use std::{cell::Cell, rc::Rc};

/// A circular horizontal footprint, world height of its lowest point,
/// world velocity and an optional flow resistance (0 uses the default).
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
pub struct WaterContact {
    pub center: [f32; 2],
    pub radius: f32,
    pub bottom: f32,
    pub velocity: [f32; 3],
    pub resistance: f32,
}
impl WaterContact {
    pub(super) fn valid(self) -> bool {
        self.center.iter().all(|c| c.abs() <= 1e7)
            && self.bottom.abs() <= 1e7
            && (0.0..=48.).contains(&self.radius)
            && self.velocity.iter().all(|s| s.abs() <= 250.)
            && (0.0..=8.).contains(&self.resistance)
    }
}
/// Sample at the corresponding contact center. The height is absolute.
#[derive(Default, Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
pub struct WaterSample {
    pub height: f32,
    pub flow: [f32; 2],
    pub foam: f32,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WaterReadings {
    pub time: f32,
    pub centers: [[f32; 2]; 4],
    pub water: [WaterSample; 4],
}
impl Renderer3D {
    /// Latest completed samples. Never waits for simulation or presentation.
    #[must_use]
    pub fn water_readings(&self) -> Option<WaterReadings> {
        self.ocean.as_ref()?.feedback.get()
    }
}
#[derive(Debug)]
pub(in crate::native) struct Feedback {
    output: usize,
    sequence: u64,
    latest: Rc<Cell<u64>>,
    sink: Rc<Cell<Option<WaterReadings>>>,
    readings: WaterReadings,
}
impl Feedback {
    pub(in crate::native) fn apply(&self, outputs: &[Vec<u8>]) {
        if self.sequence <= self.latest.get() {
            return;
        }
        let mut readings = self.readings;
        readings.water = bytemuck::pod_read_unaligned(&outputs[self.output]);
        self.latest.set(self.sequence);
        self.sink.set(Some(readings));
    }
}
impl Field {
    pub(super) fn queue_feedback(
        &self,
        batch: &mut NativeShaderBatch,
        source: ResourceId,
        settings: Ocean,
    ) -> Result<Option<Box<Feedback>>, NativeError> {
        if !settings.coast.contacts.iter().any(|c| c.radius > 0.) {
            return Ok(None);
        }
        let copy = &mut batch.batch;
        let destination = copy
            .float_table([4, 1], vec![0; 64])
            .map_err(NativeError::Recording)?;
        copy.copy_texture(TextureCopy {
            source,
            destination,
            source_origin: [4, 1024, 0],
            destination_origin: [0; 3],
            extent: [4, 1, 1],
        })
        .map_err(NativeError::Recording)?;
        Ok(Some(Box::new(Feedback {
            output: copy.readback(destination).map_err(NativeError::Recording)?,
            sequence: self.sequence + 1,
            latest: Rc::clone(&self.latest),
            sink: Rc::clone(&self.feedback),
            readings: WaterReadings {
                time: settings.time,
                centers: settings.coast.contacts.map(|c| c.center),
                water: Default::default(),
            },
        })))
    }
}
