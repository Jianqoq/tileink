//! Use the existing optional RTXGI bridge with the hybrid diffuse signal.
use super::super::reference::nrc::State;
use super::{Result, SamplingDevice, World, invalid};
use crate::{NativeTexture, scene3d::sampling::resident::texture};
use std::rc::{Rc, Weak};

#[derive(Default)]
pub(super) struct Cache {
    pub state: State,
    pub images: Option<[NativeTexture; 2]>,
    scene: Option<Weak<()>>,
    pub training_frames: u32,
}

impl Cache {
    pub fn prepare(
        &mut self,
        device: &SamplingDevice,
        world: World<'_>,
        size: [u32; 2],
    ) -> Result<bool> {
        let World::Device(scene) = world else {
            return Ok(false);
        };
        let identity = Rc::downgrade(world.bound().identity());
        if self
            .scene
            .as_ref()
            .is_none_or(|previous| !previous.ptr_eq(&identity))
        {
            self.training_frames = 0;
            self.scene = Some(identity);
        }
        if !self.state.prepare(true, device, size, scene) {
            self.images = None;
            return Ok(false);
        }
        if self
            .images
            .as_ref()
            .is_none_or(|images| images[0].size != size)
        {
            self.images = Some([texture(device, size)?, texture(device, size)?]);
            self.training_frames = 0;
        }
        Ok(true)
    }

    pub fn end(&mut self) -> Result<()> {
        self.state
            .current()
            .ok_or_else(|| invalid("missing hybrid NRC session"))?
            .end()?;
        self.training_frames = self.training_frames.saturating_add(1);
        Ok(())
    }

    pub fn bytes(&self) -> u64 {
        self.state.current().map_or(0, |network| network.bytes())
            + self.images.as_ref().map_or(0, |images| {
                32 * u64::from(images[0].size[0]) * u64::from(images[0].size[1])
            })
    }
}
