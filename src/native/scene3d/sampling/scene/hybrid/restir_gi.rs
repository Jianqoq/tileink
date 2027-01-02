//! Private per-view state for NVIDIA RTXDI's tiled, 32-byte GI records.
use super::{Light, RestirGi, Result, SamplingDevice, World, invalid};
use crate::{
    NativeError, NativeShaderBatch, NativeShaderResource, NativeTexture,
    native::runtime::buffer::Buffer, scene3d::sampling::resident::texture,
};
use std::rc::{Rc, Weak};

pub(in crate::native::scene3d) struct Source(Weak<()>, Option<Light>);

impl Source {
    pub(super) fn new(world: World<'_>, key: Option<Light>) -> Self {
        Self(Rc::downgrade(world.bound().identity()), key)
    }

    pub fn matches(&self, previous: &Self) -> bool {
        self.0.ptr_eq(&previous.0) && self.1 == previous.1
    }
}

pub(in crate::native::scene3d) struct History {
    pub signal: NativeTexture,
    positions: NativeTexture,
    records: Buffer,
    row_pitch: u32,
    array_pitch: u32,
    source: Option<Source>,
}

impl History {
    pub fn acquire<'a>(
        slot: &'a mut Option<Self>,
        device: &SamplingDevice,
        size: [u32; 2],
    ) -> Result<&'a Self> {
        if slot
            .as_ref()
            .is_none_or(|history| history.signal.size != size)
        {
            let width = size[0].div_ceil(16);
            let height = size[1].div_ceil(16);
            let row_pitch = width
                .checked_mul(256)
                .ok_or_else(|| invalid("ReSTIR GI row overflow"))?;
            let array_pitch = row_pitch
                .checked_mul(height)
                .ok_or_else(|| invalid("ReSTIR GI array overflow"))?;
            let adapter = &device.context.adapter;
            let bytes = array_pitch
                .checked_mul(64)
                .filter(|&bytes| bytes <= adapter.limits().storage_buffer_bytes)
                .ok_or_else(|| invalid("ReSTIR GI history exceeds storage limit"))?;
            let records = Buffer::new(adapter, bytes as usize).map_err(NativeError::Recording)?;
            *slot = Some(Self {
                signal: texture(device, size)?,
                positions: texture(device, [size[0], 2 * size[1]])?,
                records,
                row_pitch,
                array_pitch,
                source: None,
            });
        }
        slot.as_ref()
            .ok_or_else(|| invalid("missing ReSTIR GI history"))
    }

    pub fn bind(
        &self,
        batch: &mut NativeShaderBatch,
        settings: RestirGi,
        continuation: f32,
        frame: u32,
        previous: bool,
        source: &Source,
    ) -> Result<(
        NativeShaderResource,
        NativeShaderResource,
        NativeShaderResource,
    )> {
        // RTXDI's packed record keeps a world position and normal. Without
        // object-local endpoint data it cannot follow a moved surface.
        let previous = previous
            && settings.history != 0
            && self
                .source
                .as_ref()
                .is_some_and(|last| source.matches(last));
        let record = if previous {
            batch.batch.import_buffer(&self.records, &[])
        } else {
            batch.batch.overwrite_buffer(&self.records)
        }
        .map(NativeShaderResource)
        .map_err(NativeError::Recording)?;
        let positions = if previous {
            batch.import_texture(&self.positions)?
        } else {
            batch.overwrite_texture(&self.positions)?
        };
        let options = batch.buffer(
            bytemuck::cast_slice(&[
                self.row_pitch,
                self.array_pitch,
                frame,
                if previous { settings.history } else { 0 },
                settings.neighbors,
                settings.spatial_radius.to_bits(),
                continuation.to_bits(),
                settings.bounces,
            ])
            .to_vec(),
        )?;
        Ok((positions, record, options))
    }

    pub fn bytes(&self) -> u64 {
        u64::from(self.array_pitch) * 64
            + u64::from(self.signal.size[0]) * u64::from(self.signal.size[1]) * 48
    }

    pub fn publish(&mut self, source: Option<Source>) {
        self.source = source;
    }
}
