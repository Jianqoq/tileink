//! Per-view feedback, never radiance. The two banks are swapped only after
//! successful submission. A bank ends with tile lists, votes and an integer global sampling table.
use super::{NativeShaderBatch, Result, invalid, reservoir::Stamp};
use crate::{
    NativeError, NativeShaderResource, ShaderBindingKind as B, ShaderPipeline,
    ShaderResourceKind as R, ShaderSources,
    native::runtime::{adapter::Adapter, buffer::Buffer},
};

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
            (3, "hierarchy", B::Texture),
            (4, "sources", B::Texture),
        ]);
    }
    let body = if entry == "nee_reduce" {
        include_str!("../../../../../shaders/sampling/scene/nee_reduce.hlsli")
    } else {
        include_str!("../../../../../shaders/sampling/scene/nee_build.hlsli")
    };
    let address = super::super::light_tree::ADDRESS;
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
        [emitters, tree]: [NativeShaderResource; 2],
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
        b.record(&self.counts, &[config, next, prior, tree, emitters])?;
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
