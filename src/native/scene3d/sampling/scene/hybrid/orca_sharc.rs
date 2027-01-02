//! Shared sparse cache updates, followed by full-resolution diffuse resolve.
use super::super::{
    RadianceCache, SharcTuning,
    radiance::{CacheKind, FrameSeeds},
    reference::frame_cache::Grid,
};
use super::{OrcaSharc, Result, SamplingDevice, invalid, restir_gi::Source};
use crate::{
    NativeShaderBatch, NativeShaderResource, NativeTexture, scene3d::sampling::resident::texture,
};

#[derive(Default)]
pub(in crate::native::scene3d) struct Cache {
    grid: Option<Grid>,
    images: Option<[NativeTexture; 2]>,
    source: Option<(Source, [f32; 4])>,
}

pub(in crate::native::scene3d) struct Frame<'a> {
    pub seeds: &'a NativeTexture,
    pub signal: &'a NativeTexture,
    pub table: NativeShaderResource,
    pub options: NativeShaderResource,
    grid: &'a Grid,
    eyes: Option<[[f32; 4]; 2]>,
}

impl Cache {
    #[allow(
        clippy::too_many_arguments,
        reason = "Explicit resources and history for one cache frame"
    )]
    pub fn begin_frame(
        &mut self,
        batch: &mut NativeShaderBatch,
        device: &SamplingDevice,
        size: [u32; 2],
        settings: OrcaSharc,
        source: &Source,
        eye: [f32; 4],
        history: bool,
    ) -> Result<Frame<'_>> {
        let seeds = self.prepare(device, size, settings)?;
        self.begin(batch, seeds, settings.bounces, source, eye, history)
    }

    fn prepare(
        &mut self,
        device: &SamplingDevice,
        size: [u32; 2],
        settings: OrcaSharc,
    ) -> Result<FrameSeeds> {
        let policy = RadianceCache::OrcaSharc {
            seed_percent: settings.seed_percent,
            voxel_size: settings.voxel_size,
        };
        let seeds = policy
            .frame_seeds(size)?
            .filter(|seeds| seeds.kind == CacheKind::Both)
            .unwrap_or_else(|| FrameSeeds {
                kind: CacheKind::Both,
                count: size[0] * size[1],
                rows: size[1],
                scale: settings.voxel_size.recip(),
            });
        let extent = seeds.grid(size).extent;
        if self
            .images
            .as_ref()
            .is_none_or(|[s, o]| s.size != extent || o.size != size)
        {
            self.images = Some([texture(device, extent)?, texture(device, size)?]);
            self.source = None;
        }
        let old_slots = self.grid.as_ref().map(Grid::slots);
        let grid = Grid::prepare(
            &mut self.grid,
            &device.context.adapter,
            seeds,
            false,
            SharcTuning::default(),
        )?;
        if old_slots != Some(grid.slots()) {
            self.source = None;
        }
        Ok(seeds)
    }

    fn begin(
        &self,
        batch: &mut NativeShaderBatch,
        seeds: FrameSeeds,
        bounces: u32,
        source: &Source,
        eye: [f32; 4],
        history: bool,
    ) -> Result<Frame<'_>> {
        let grid = self
            .grid
            .as_ref()
            .ok_or_else(|| invalid("missing ORCA and SHaRC grid"))?;
        let [seed_image, signal] = self
            .images
            .as_ref()
            .ok_or_else(|| invalid("missing ORCA outputs"))?;
        let eyes = self
            .source
            .as_ref()
            .filter(|(last, _)| history && source.matches(last))
            .map(|(_, old_eye)| [eye, *old_eye]);
        batch.profile_group("Hybrid indirect / ORCA + SHaRC clear");
        let table = grid.bind_frame(batch, eyes.is_some())?;
        let options = batch.buffer(
            bytemuck::cast_slice(&[
                grid.slots(),
                seeds.scale.to_bits(),
                seeds.count,
                seeds.rows,
                bounces,
                seed_image.size[0],
                seed_image.size[1],
                0,
            ])
            .to_vec(),
        )?;
        Ok(Frame {
            seeds: seed_image,
            signal,
            table,
            options,
            grid,
            eyes,
        })
    }

    pub fn publish(&mut self, source: Source, eye: [f32; 4]) {
        self.source = Some((source, eye));
    }

    pub fn bytes(&self) -> u64 {
        self.grid.as_ref().map_or(0, Grid::bytes)
            + self.images.as_ref().map_or(0, |images| {
                images
                    .iter()
                    .map(|t| u64::from(t.size[0]) * u64::from(t.size[1]) * 16)
                    .sum::<u64>()
            })
    }
}

impl Frame<'_> {
    pub fn resolve(&self, batch: &mut NativeShaderBatch) -> Result<bool> {
        self.grid.record_resolve(batch, self.table, self.eyes)
    }

    pub fn publish(&self, batch: &mut NativeShaderBatch) -> Result<()> {
        self.grid.record_publish(batch, self.table)
    }
}
