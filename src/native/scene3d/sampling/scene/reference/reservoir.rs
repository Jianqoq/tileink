//! Per-view `ReSTIR` path history. The previous bank is immutable for a full
//! frame. Only a successfully submitted full-screen pass publishes its peer.
use super::super::{GpuVisibility, RestirPtEnhanced, light::LightSet};
use super::{NativeShaderBatch, Result, invalid};
use crate::{
    NativeError, NativeShaderResource, ShaderBindingKind as B, ShaderPipeline,
    ShaderResourceKind as R, ShaderSources,
    native::runtime::{adapter::Adapter, buffer::Buffer},
};
use std::rc::{Rc, Weak};

fn bank_bytes([w, h]: [u32; 2], limit: u32) -> Result<u32> {
    // The duplication pass folds the confidence limit into the record.
    w.checked_mul(h)
        .and_then(|n| n.checked_mul(64))
        .filter(|&n| n > 0 && n <= limit)
        .ok_or_else(|| invalid("ReSTIR PT reservoir exceeds device buffer capacity"))
}

fn duplication_kernel(size: [u32; 2]) -> Result<ShaderPipeline> {
    super::super::super::gpu::program(
        ShaderSources {
            hlsl: Some(
                include_str!("../../../../../shaders/sampling/scene/pt_duplication.hlsli").into(),
            ),
            metal: None,
        },
        "pt_duplication",
        size,
        &[R::Buffer, R::Buffer],
        vec![
            (0, "limits", B::Uniform(16)),
            (1, "records", B::ReadWriteBuffer),
        ],
    )
    .map_err(|e| invalid(&e.to_string()))
}

pub(super) struct Stamp {
    stream: Weak<()>,
    lights: Weak<LightSet>,
    palette: Weak<()>,
    serial: u64,
    frame: u32,
    path: [u32; 4],
}

impl Stamp {
    pub fn capture(
        primary: &GpuVisibility,
        lights: &Rc<LightSet>,
        settings: super::super::TransportSettings,
        roulette: Option<f32>,
    ) -> Result<Self> {
        Ok(Self {
            stream: Rc::downgrade(&primary.stream),
            lights: Rc::downgrade(lights),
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

    pub(super) fn follows(&self, prior: &Self) -> bool {
        self.follows_camera(prior) && self.lights.ptr_eq(&prior.lights)
    }

    // NEE proposals are re-evaluated at current light slots. Unlike path
    // reservoirs, they do not require an unchanged illumination table.
    pub(super) fn follows_camera(&self, prior: &Self) -> bool {
        self.serial == prior.serial.wrapping_add(1)
            && self.frame == prior.frame.wrapping_add(1)
            && self.stream.ptr_eq(&prior.stream)
            && self.palette.ptr_eq(&prior.palette)
            && self.path == prior.path
    }
}

pub(super) struct History {
    options: RestirPtEnhanced,
    size: [u32; 2],
    duplication: Option<ShaderPipeline>,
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
        options: RestirPtEnhanced,
        stamp: &Stamp,
    ) -> Result<bool> {
        let bytes = bank_bytes(size, adapter.limits().storage_buffer_bytes)?;
        if let Some(h) = active.as_mut().filter(|h| h.size == size) {
            // A confidence or pairing edit invalidates history, but does
            // not change storage. Keep the banks and overwrite the next one.
            if h.options != options {
                if options.max_history > 1 && h.duplication.is_none() {
                    h.duplication = Some(duplication_kernel(size)?);
                }
                h.options = options;
                h.last = None;
                h.index = 0;
            }
        } else {
            let allocate = || Buffer::new(adapter, bytes as usize).map_err(NativeError::Recording);
            *active = Some(Self {
                options,
                size,
                duplication: (options.max_history > 1)
                    .then(|| duplication_kernel(size))
                    .transpose()?,
                banks: [allocate()?, allocate()?],
                last: None,
                index: 0,
                bytes,
            });
        }
        Ok(active
            .as_ref()
            .and_then(|h| h.last.as_ref())
            .is_some_and(|last| stamp.follows(last)))
    }

    pub fn bytes(&self) -> u64 {
        2 * u64::from(self.bytes)
    }

    pub fn bind(&self, b: &mut NativeShaderBatch) -> Result<[NativeShaderResource; 2]> {
        let prior = if self.last.is_some() {
            NativeShaderResource(
                b.batch
                    .read_buffer(&self.banks[0])
                    .map_err(NativeError::Recording)?,
            )
        } else {
            // No prior reads on the first frame, even for partial edge tiles.
            b.buffer(vec![0; 16])?
        };
        let next = b
            .batch
            .overwrite_buffer(&self.banks[1])
            .map_err(NativeError::Recording)?;
        Ok([prior, NativeShaderResource(next)])
    }

    pub fn index(&self) -> Option<u32> {
        self.last.as_ref().map(|_| self.index)
    }

    // No extra pass for the default confidence cap: it cannot be reduced.
    pub fn finish(&self, b: &mut NativeShaderBatch, next: NativeShaderResource) -> Result<()> {
        if let Some(kernel) = &self.duplication
            && self.options.max_history > 1
        {
            let [w, h] = self.size;
            let config =
                b.buffer(bytemuck::cast_slice(&[w, h, self.options.max_history, 0]).to_vec())?;
            b.record(kernel, &[config, next])?;
        }
        Ok(())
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
fn restir_pt_banks_use_one_record_per_pixel_without_overflow() {
    assert_eq!(bank_bytes([1920, 1080], u32::MAX).unwrap(), 132_710_400);
    assert_eq!(bank_bytes([3840, 2160], 1 << 29).unwrap(), 530_841_600);
    assert!(bank_bytes([3840, 2160], 1 << 28).is_err());
    assert!(bank_bytes([u32::MAX, 2], u32::MAX).is_err());
    assert!(bank_bytes([65536, 1024], u32::MAX).is_err());
}

#[cfg(any(feature = "dx12", feature = "vulkan"))]
#[test]
fn restir_pt_duplication_counts_donors_across_tiles() -> Result<()> {
    use super::super::super::{SamplingDevice, resident};
    use crate::{NativeBackend, NativeContext};
    let api = if cfg!(feature = "dx12") {
        NativeBackend::Dx12
    } else {
        NativeBackend::Vulkan
    };
    let ctx = NativeContext::new(api, &Default::default())?;
    let d = SamplingDevice::new(&ctx);
    let size = [29u32, 19];
    let [w, h] = size;
    let cap = 20u32;
    // The common donor fills a full kernel in the interior. Vary the
    // pivot bits, include empty pixels and a rare pair exactly 8px apart.
    let mut records = Vec::new();
    for y in 0..h {
        for x in 0..w {
            let mut r = [0u32; 16];
            let (source, frame) = match (x, y) {
                (4 | 12, 0) => (41, 7),
                (21, 0) => (41, 7), // outside the second pixel's window
                (13, 0) => (41, 8),
                _ if x >= 23 => (11 + x + y * w, 3),
                _ => (1, 2),
            };
            r[0] = source | ((x & 3) << 26);
            r[1] = frame;
            r[3] = if x == 3 || y == 18 { 0 } else { 1f32.to_bits() };
            r[15] = 0x943a_0005 | (if x == 5 { 2 } else { cap } << 8);
            records.push(r);
        }
    }
    let image = resident::texture(&d, size)?;
    let mut b = NativeShaderBatch::new(&ctx);
    let data = b.buffer(bytemuck::cast_slice(&records).to_vec())?;
    let config = b.buffer(bytemuck::cast_slice(&[w, h, cap, 0]).to_vec())?;
    b.record(&duplication_kernel(size)?, &[config, data])?;
    let read = resident::build(
        size,
        &["pt_prior"],
        "",
        "",
        r"
        if(all(p<settings.region.xy)){
            uint meta=pt_prior.Load((p.x+p.y*settings.region.x)*64u+60u);
            TI_STORE(p,float4(meta&255u,(meta>>8u)&255u,meta>>16u,1));
        }
    }",
    )?;
    let params = b.buffer(bytemuck::bytes_of(&resident::params(size)).to_vec())?;
    let output = b.overwrite_texture(&image)?;
    b.record(&read, &[params, data, output])?;
    b.submit()?.wait()?;
    for (p, actual) in d.read_f32(&image)?.iter().enumerate() {
        let a = records[p];
        let width = w as usize;
        let copies = records
            .iter()
            .enumerate()
            .filter(|&(q, r)| {
                p != q
                    && (p % width).abs_diff(q % width) <= 8
                    && (p / width).abs_diff(q / width) <= 8
                    && r[3] != 0
                    && a[3] != 0
                    && r[1] == a[1]
                    && (a[0] ^ r[0]) & 0x03ff_ffff == 0
            })
            .count();
        let limit = (20. - 19. * (copies as f32 / 288.).powf(0.1)).round();
        let expected = limit.min(((a[15] >> 8) & 255) as f32);
        assert_eq!(
            *actual,
            [5., expected, 0x943a as f32, 1.],
            "pixel {p}, {copies} copies"
        );
    }
    ctx.check_validation()
}
