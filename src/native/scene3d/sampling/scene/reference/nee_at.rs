//! Per-view feedback, never radiance. The two banks are swapped only after
//! successful submission. A bank ends with tile lists, votes and an integer global sampling table.
use super::{GpuVisibility, NativeShaderBatch, Result, invalid};
use crate::{
    NativeError, NativeShaderResource, ShaderBindingKind as B, ShaderPipeline,
    ShaderResourceKind as R, ShaderSources,
    native::runtime::{adapter::Adapter, buffer::Buffer},
};
use std::rc::{Rc, Weak};

// Light identities are checked separately when a previous vote is read.
pub(super) struct Stamp {
    stream: Weak<()>,
    palette: Weak<()>,
    serial: u64,
    frame: u32,
    path: [u32; 4],
}

impl Stamp {
    pub fn capture(
        primary: &GpuVisibility,
        settings: super::super::TransportSettings,
        roulette: Option<f32>,
    ) -> Result<Self> {
        Ok(Self {
            stream: Rc::downgrade(&primary.stream),
            palette: Rc::downgrade(&primary.palette()?.revision),
            serial: primary.serial,
            frame: settings.frame,
            path: [
                settings.rays.seed,
                settings.rays.max_bounces,
                settings.rays.exterior_ior.to_bits(),
                roulette.unwrap_or_default().to_bits(),
            ],
        })
    }
    pub(super) fn follows_camera(&self, prior: &Self) -> bool {
        self.serial == prior.serial.wrapping_add(1)
            && self.frame == prior.frame.wrapping_add(1)
            && self.stream.ptr_eq(&prior.stream)
            && self.palette.ptr_eq(&prior.palette)
            && self.path == prior.path
    }
}

fn bank_bytes([w, h]: [u32; 2], lights: u32, limit: u32) -> Result<u32> {
    let tiles = ((u64::from(w) + 14) / 8) * ((u64::from(h) + 14) / 8);
    let pixels = u64::from(w) * u64::from(h);
    let n = u64::from(lights);
    let proxies = (n * 16).min(3 * 1024 * 1024);
    let bytes = pixels
        .saturating_mul(24)
        .saturating_add(tiles.saturating_mul(512))
        .saturating_add(4 * (n * 8 + 2 + n.div_ceil(64) + proxies + (4 * n).min(262_144)));
    if pixels == 0 || !(2..=1_048_576).contains(&lights) || bytes > u64::from(limit) {
        return Err(invalid("NEE-AT exceeds device buffer capacity"));
    }
    Ok(bytes as u32)
}

fn kernel(size: [u32; 2], entry: &'static str) -> Result<ShaderPipeline> {
    let mut kinds = vec![R::Buffer, R::Buffer];
    let mut bindings = vec![
        (0, "limits", B::Uniform(48)),
        (1, "records", B::ReadWriteBuffer),
    ];
    if entry == "nee_counts" {
        kinds.extend([
            R::Buffer,
            R::Texture(crate::ShaderTextureFormat::Rgba32Float),
            R::Texture(crate::ShaderTextureFormat::Rgba32Float),
        ]);
        bindings.extend([
            (2, "history", B::ReadBuffer),
            (3, "distribution", B::Texture),
            (4, "sources", B::Texture),
        ]);
    }
    let body = if matches!(entry, "nee_neighborhood" | "nee_reduce") {
        include_str!("../../../../../shaders/sampling/scene/nee_reduce.hlsli")
    } else {
        include_str!("../../../../../shaders/sampling/scene/nee_build.hlsli")
    };
    let address = super::super::light_distribution::ADDRESS;
    let layout = include_str!("../../../../../shaders/sampling/scene/nee_layout.hlsli");
    let src = format!(
        "
cbuffer limits:register(b0) {{
    uint2 extent; uint lights; uint frame;
    uint base; uint continuous; float pixel; uint perspective;
    float4 eye;
}};
#define AT_SIZE extent
#define AT_LIGHTS lights
{layout}
{address}
{body}
"
    );
    super::super::super::gpu::program(
        ShaderSources {
            hlsl: Some(src),
            metal: None,
        },
        entry,
        size,
        &kinds,
        bindings,
    )
    .map_err(|e| invalid(&e.to_string()))
}

pub(super) struct History {
    size: [u32; 2],
    lights: u32,
    clear: ShaderPipeline,
    counts: ShaderPipeline,
    offsets: ShaderPipeline,
    fill: ShaderPipeline,
    neighborhood: ShaderPipeline,
    reduce: ShaderPipeline,
    banks: [Buffer; 2],
    last: Option<Stamp>,
    index: u32,
    bytes: u32,
}

impl History {
    pub fn prepare(
        active: &mut Option<Self>,
        adapter: &Adapter,
        size: [u32; 2],
        lights: u32,
        stamp: &Stamp,
    ) -> Result<bool> {
        if let Some(h) = active
            .as_ref()
            .filter(|h| h.size == size && h.lights == lights)
        {
            return Ok(h.last.as_ref().is_some_and(|s| stamp.follows_camera(s)));
        }
        let bytes = bank_bytes(size, lights, adapter.limits().storage_buffer_bytes)?;
        let allocate = || Buffer::new(adapter, bytes as usize).map_err(NativeError::Recording);
        *active = Some(Self {
            size,
            lights,
            bytes,
            clear: kernel(
                [1024, (lights * 4).min(262_144).div_ceil(1024)],
                "nee_clear",
            )?,
            counts: kernel([1024, lights.div_ceil(1024)], "nee_counts")?,
            offsets: kernel([1, 1], "nee_offsets")?,
            fill: kernel([1024, lights.div_ceil(1024)], "nee_fill")?,
            neighborhood: kernel(size.map(|d| d.div_ceil(2)), "nee_neighborhood")?,
            reduce: kernel(size.map(|d| d + 7), "nee_reduce")?,
            banks: [allocate()?, allocate()?],
            last: None,
            index: 0,
        });
        Ok(false)
    }

    pub fn bytes(&self) -> u64 {
        u64::from(self.bytes) * 2
    }

    pub fn bind(
        &self,
        b: &mut NativeShaderBatch,
        [emitters, distribution]: [NativeShaderResource; 2],
        frame: u32,
        raw: &[[u32; 4]],
    ) -> Result<([NativeShaderResource; 2], NativeShaderResource)> {
        let prior = if self.last.is_some() {
            NativeShaderResource(
                b.batch
                    .read_buffer(&self.banks[0])
                    .map_err(NativeError::Recording)?,
            )
        } else {
            b.buffer(vec![0; 16])?
        };
        let next = NativeShaderResource(
            b.batch
                .overwrite_buffer(&self.banks[1])
                .map_err(NativeError::Recording)?,
        );
        let [w, h] = self.size;
        let config = b.buffer(
            bytemuck::cast_slice(&[
                w,
                h,
                self.lights,
                frame,
                self.lights.next_power_of_two(),
                raw[18][0],
                raw[6][0],
                raw[6][1],
                raw[2][0],
                raw[2][1],
                raw[2][2],
                0,
            ])
            .to_vec(),
        )?;
        b.record(&self.clear, &[config, next])?;
        b.record(&self.counts, &[config, next, prior, distribution, emitters])?;
        b.record(&self.offsets, &[config, next])?;
        b.record(&self.fill, &[config, next])?;
        Ok(([prior, next], config))
    }

    pub fn finish(
        &self,
        b: &mut NativeShaderBatch,
        next: NativeShaderResource,
        config: NativeShaderResource,
    ) -> Result<()> {
        b.record(&self.neighborhood, &[config, next])?;
        b.record(&self.reduce, &[config, next])?;
        Ok(())
    }

    pub fn index(&self) -> Option<u32> {
        self.last.as_ref().map(|_| self.index)
    }

    pub fn publish(&mut self, stamp: Stamp, continued: bool) {
        self.index = if continued {
            self.index.saturating_add(1)
        } else {
            0
        };
        self.banks.swap(0, 1);
        self.last = Some(stamp);
    }
}

#[test]
fn nee_at_storage_includes_partial_tiles_and_null_bin() {
    assert_eq!(bank_bytes([17, 9], 3, 7092).unwrap(), 7092);
    assert!(bank_bytes([17, 9], 3, 7091).is_err());
    assert!(bank_bytes([u32::MAX; 2], 2, u32::MAX).is_err());
    assert!(bank_bytes([0, 1], 1, u32::MAX).is_err());
}

#[test]
fn nee_at_fill_partitions_skewed_runs_and_a_partial_page() -> Result<()> {
    let ctx = crate::scene3d::lifetime_tests::context()?;
    if !super::SamplingDevice::new(&ctx).supports_ray_queries() {
        return Ok(());
    }
    // A dominant light spans groups. Repeated prefixes represent followers
    // in a cluster. The final page contains only its first three keys.
    const LIGHTS: u32 = 64 * 64 + 3;
    let mut words = vec![0u32; bank_bytes([1, 1], LIGHTS, u32::MAX)? as usize / 4];
    let ends = 6 + 128 + 2 * (LIGHTS as usize + 1);
    let pages = ends + LIGHTS as usize;
    let proxies = words.len() - 16 * LIGHTS as usize;
    words[proxies..].fill(u32::MAX);
    let mut expected = Vec::new();
    for key in 0..LIGHTS {
        let run = match key {
            63 => 31_001,
            64 => 123,
            65..=127 => 0,
            128 => 2046,
            129 => 2047,
            130 => 2048,
            _ if key + 1 == LIGHTS => 1_231,
            _ if key.is_multiple_of(4) => 1,
            _ => 0,
        };
        let page = pages + (key / 64) as usize;
        words[page] += run;
        words[ends + key as usize] = words[page];
        let exponent = if key == 64 { 6u32 } else { 0u32 };
        words[ends - LIGHTS as usize + key as usize] = run | (exponent << 24);
        expected.extend(std::iter::repeat_n(
            (key, 1u32 << exponent, run),
            run as usize,
        ));
    }
    let mut batch = NativeShaderBatch::new(&ctx);
    let params = batch
        .buffer(bytemuck::cast_slice(&[1u32, 1, LIGHTS, 0, 0, 0, 0, 1, 0, 0, 0, 0]).to_vec())?;
    let next = batch.buffer(bytemuck::cast_slice(&words).to_vec())?;
    batch.record(&kernel([1, 1], "nee_offsets")?, &[params, next])?;
    batch.record(
        &kernel([1024, LIGHTS.div_ceil(1024)], "nee_fill")?,
        &[params, next],
    )?;
    batch
        .batch
        .readback(next.0)
        .map_err(NativeError::Recording)?;
    let data = ctx.submit_compute(&batch.batch)?.readback()?;
    let result: &[u32] = bytemuck::cast_slice(&data[0]);
    for (&proxy, &(first, width, count)) in result[proxies..].iter().zip(&expected) {
        let code = proxy & 0x1f_ffff;
        assert_eq!(code & code.wrapping_neg(), width);
        assert_eq!((code - width) / 2, first);
        assert_eq!(proxy >> 21, count.min(2047));
        assert_eq!(
            result[ends - LIGHTS as usize + first as usize] & 0xff_ffff,
            count
        );
    }
    assert!(
        result[proxies + expected.len()..]
            .iter()
            .all(|&v| v == u32::MAX)
    );
    Ok(())
}

#[test]
fn nee_at_local_votes_keep_facing_patches_and_exact_multiplicities() -> Result<()> {
    let ctx = crate::scene3d::lifetime_tests::context()?;
    let device = super::SamplingDevice::new(&ctx);
    if !device.supports_ray_queries() {
        return Ok(());
    }
    // Same power, bounds and owner. Only the last face points backwards.
    let mut emitters = [[0.; 4]; 20];
    let mut flux = [[0.; 4]; 12];
    flux[0][0] = 4.;
    for i in 0..4 {
        emitters[i] = [1., 1., 1., 4.];
        emitters[4 + i] = [0., 0., 2., 0.];
        emitters[8 + i][0] = 1.;
        emitters[12 + i][1] = if i == 3 { -1. } else { 1. };
        flux[8 + i][0] = 1.;
    }
    let sources = device.upload([4, 5], &emitters)?;
    let distribution = device.upload([4, 3], &flux)?;
    let mut batch = NativeShaderBatch::new(&ctx);
    let src = batch.import_texture(&sources)?;
    let dist = batch.import_texture(&distribution)?;
    let config = batch.buffer(
        bytemuck::cast_slice(&[8u32, 8, 4, 0, 4, 0, 0.01f32.to_bits(), 1, 0, 0, 0, 0]).to_vec(),
    )?;
    let prior = batch.buffer(vec![0; 16])?;
    let mut bank = vec![0u32; bank_bytes([8, 8], 4, u32::MAX)? as usize / 4];
    for i in 0..64 {
        bank[6 * i + 2] = 1 + (i % 4) as u32;
        bank[6 * i + 3] = if i == 0 { 60000f32 } else { 1. }.to_bits();
    }
    let next = batch.buffer(bytemuck::cast_slice(&bank).to_vec())?;
    batch.record(
        &kernel([8, 8], "nee_counts")?,
        &[config, next, prior, dist, src],
    )?;
    for entry in ["nee_offsets", "nee_fill", "nee_neighborhood", "nee_reduce"] {
        batch.record(&kernel([8, 8], entry)?, &[config, next])?;
    }
    batch
        .batch
        .readback(next.0)
        .map_err(NativeError::Recording)?;
    let data = ctx.submit_compute(&batch.batch)?.readback()?;
    let words: &[u32] = bytemuck::cast_slice(&data[0]);
    let tiles = 64 * 6;
    let bins = tiles + 4 * 128;
    assert_eq!(&words[bins..bins + 5], &[64, 16, 16, 16, 16]);
    let runs = &words[bins + 6..bins + 10];
    assert_eq!(
        runs.iter().map(|n| n >> 24).collect::<Vec<_>>(),
        [1, 1, 0, 0]
    );
    let list = &words[tiles..tiles + 128];
    assert!(list.is_sorted());
    let light = |entry: u32| {
        let code = entry >> 8;
        assert_ne!(code, 0);
        let width = code & code.wrapping_neg();
        let leader = (code - width) / 2;
        assert_eq!(width, 1 << (runs[leader as usize] >> 24));
        leader + 1
    };
    // A single bright vote must not suppress the entire receiver tile.
    for key in [1, 3, 4] {
        assert!(list.iter().any(|&entry| light(entry) == key));
    }
    for group in list.chunk_by(|a, b| a >> 8 == b >> 8) {
        assert!(matches!(light(group[0]), 1 | 3 | 4));
        assert!(
            group
                .iter()
                .all(|entry| (entry & 255) as usize == group.len())
        );
    }
    Ok(())
}
