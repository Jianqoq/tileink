//! Use the existing optional RTXGI bridge with the hybrid diffuse signal.
use super::super::reference::nrc::{Preparation, State};
use super::{Result, SamplingDevice, World, invalid};
use crate::{NativeTexture, scene3d::sampling::resident::texture};

#[derive(Default)]
pub(in crate::native::scene3d) struct Cache {
    pub state: State,
    pub prefix: Option<NativeTexture>,
    generation: Option<u64>,
    pub training_frames: u32,
}

impl Cache {
    pub(super) fn prepare(
        &mut self,
        device: &SamplingDevice,
        world: World<'_>,
        size: [u32; 2],
        generation: u64,
        streaming_bounds: Option<[[f32; 3]; 2]>,
    ) -> Result<bool> {
        let World::Device(scene) = world else {
            return Ok(false);
        };
        if self.generation != Some(generation) {
            self.state = State::default();
            self.training_frames = 0;
            self.generation = Some(generation);
        }
        match self.state.prepare(
            true,
            device,
            size,
            scene,
            true,
            streaming_bounds.map(|bounds| bounds.map(glam::Vec3::from_array)),
        ) {
            None => {
                self.prefix = None;
                return Ok(false);
            }
            Some(Preparation::Configured) => self.training_frames = 0,
            Some(Preparation::Reused) => {}
        }
        if self
            .prefix
            .as_ref()
            .is_none_or(|prefix| prefix.size != size)
        {
            self.prefix = Some(texture(device, size)?);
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
            + self.prefix.as_ref().map_or(0, |prefix| {
                16 * u64::from(prefix.size[0]) * u64::from(prefix.size[1])
            })
    }
}
