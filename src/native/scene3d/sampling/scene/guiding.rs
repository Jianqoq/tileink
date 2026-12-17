//! Ping-pong directional samples. History is camera-local, not a radiance
//! replacement. A stale proposal would increase variance, so discard it on
//! camera cuts, discontinuous scene revisions, light edits and skipped frames.
use super::{GpuVisibility, Result, light::LightSet};
use crate::NativeTexture;
use std::rc::{Rc, Weak};

pub(super) struct Field {
    pub samples: [NativeTexture; 2],
    pub hits: NativeTexture,
    stream: Weak<()>,
    lights: Weak<LightSet>,
    serial: u64,
}
impl Field {
    pub fn new(primary: &GpuVisibility) -> Result<Self> {
        let (device, size) = primary.extent();
        let make = || super::super::resident::texture(device, size);
        Ok(Self {
            samples: [make()?, make()?],
            hits: primary.hits().clone(),
            stream: Weak::new(),
            lights: Weak::new(),
            serial: 0,
        })
    }
    pub fn valid(&self, primary: &GpuVisibility, lights: &Rc<LightSet>) -> bool {
        self.stream.ptr_eq(&Rc::downgrade(&primary.stream))
            && self.serial.wrapping_add(1) == primary.serial
            && self.lights.ptr_eq(&Rc::downgrade(lights))
    }
    pub fn publish(&mut self, primary: &GpuVisibility, lights: &Rc<LightSet>) {
        self.samples.swap(0, 1);
        self.hits = primary.hits().clone();
        self.serial = primary.serial;
        self.stream = Rc::downgrade(&primary.stream);
        self.lights = Rc::downgrade(lights);
    }
}
