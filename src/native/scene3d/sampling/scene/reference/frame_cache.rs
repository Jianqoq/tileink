//! ORCA and `SHaRC` share disjoint seed and lookup dispatches and one UAV.
//! Only the `SHaRC` region can be imported from an earlier submission.
use super::super::{
    light::LightSet,
    radiance::{CacheKind, FrameSeeds, SHARC_BYTES},
};
use super::{NativeShaderBatch, Result, ShaderPipeline, invalid, nee_at};
use crate::{
    NativeError, NativeShaderResource, ShaderBindingKind as B, ShaderResourceKind as R,
    ShaderSources,
    native::runtime::{adapter::Adapter, buffer::Buffer},
};
use std::rc::{Rc, Weak};

const ORCA_BYTES: u32 = 24;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Layout {
    kind: CacheKind,
    slots: u32,
}

impl Layout {
    fn new(kind: CacheKind, seeds: u32, limit: u32) -> Result<Self> {
        // Cap the two regions together. A full bucket always falls back to tracing.
        let mut layout = Self { kind, slots: 1 };
        let max_slots = (limit.min(128 << 20) / layout.bytes()).min(1 << 22);
        if seeds == 0 || max_slots < 8 {
            return Err(invalid("radiance cache storage unavailable"));
        }
        let ceiling = 1u32 << max_slots.ilog2();
        layout.slots = seeds.saturating_mul(8).min(ceiling).next_power_of_two();
        Ok(layout)
    }
    const fn orca_bytes(self) -> u32 {
        if self.kind.orca() {
            self.slots * ORCA_BYTES
        } else {
            0
        }
    }
    const fn bytes(self) -> u32 {
        self.orca_bytes()
            + if self.kind.sharc() {
                self.slots * SHARC_BYTES
            } else {
                0
            }
    }
    fn resolve(self) -> Result<ShaderPipeline> {
        let w = self.slots.min(1024);
        let source = format!(
            "#define TI_SHARC_BASE {}u\n#define TI_SHARC_WIDTH {w}u\n#define TI_SHARC_SLOTS {}u\n#define TI_SHARC_BYTES {SHARC_BYTES}u\n{}",
            self.orca_bytes(),
            self.slots,
            include_str!("../../../../../shaders/sampling/scene/sharc_resolve.hlsl")
        );
        super::super::super::gpu::program(
            ShaderSources {
                hlsl: Some(source),
                metal: None,
            },
            "sharc_resolve",
            [w, self.slots / w],
            &[R::Buffer],
            vec![(0, "grid", B::ReadWriteBuffer)],
        )
        .map_err(|e| invalid(&e.to_string()))
    }
}

fn clear(bytes: u32) -> Result<ShaderPipeline> {
    // Each pair of equal-size slots covers an integral number of uint4 stores.
    let stores = bytes / 16;
    let w = 1u32 << stores.trailing_zeros().min(10);
    super::super::photons::clear_buckets([w, stores / w])
}

pub(super) struct Stamp {
    camera: nee_at::Stamp,
    lights: Weak<LightSet>,
    scene: Weak<()>,
}
impl Stamp {
    pub fn new(camera: nee_at::Stamp, lights: &Rc<LightSet>, scene: &Rc<()>) -> Self {
        Self {
            camera,
            lights: Rc::downgrade(lights),
            scene: Rc::downgrade(scene),
        }
    }
    fn follows(&self, previous: &Self) -> bool {
        self.camera.follows_camera(&previous.camera)
            && self.lights.ptr_eq(&previous.lights)
            && self.scene.ptr_eq(&previous.scene)
    }
}

pub(super) struct Grid {
    buffer: Buffer,
    layout: Layout,
    clear_all: ShaderPipeline,
    clear_orca: Option<ShaderPipeline>,
    resolve: Option<ShaderPipeline>,
    last: Option<Stamp>,
}
impl Grid {
    pub fn prepare<'a>(
        current: &'a mut Option<Self>,
        adapter: &Adapter,
        seeds: FrameSeeds,
    ) -> Result<&'a Self> {
        let layout = Layout::new(
            seeds.kind,
            seeds.count,
            adapter.limits().storage_buffer_bytes,
        )?;
        if current.as_ref().is_none_or(|g| g.layout != layout) {
            *current = Some(Self {
                buffer: Buffer::new(adapter, layout.bytes() as usize)
                    .map_err(NativeError::Recording)?,
                layout,
                clear_all: clear(layout.bytes())?,
                clear_orca: (seeds.kind == CacheKind::Both)
                    .then(|| clear(layout.orca_bytes()))
                    .transpose()?,
                resolve: seeds.kind.sharc().then(|| layout.resolve()).transpose()?,
                last: None,
            });
        }
        current
            .as_ref()
            .ok_or_else(|| invalid("missing radiance cache grid"))
    }
    pub const fn slots(&self) -> u32 {
        self.layout.slots
    }
    pub fn bytes(&self) -> u64 {
        u64::from(self.layout.bytes())
    }
    pub fn bind(
        &self,
        b: &mut NativeShaderBatch,
        next: Option<&Stamp>,
    ) -> Result<NativeShaderResource> {
        let continuous = self
            .last
            .as_ref()
            .zip(next)
            .is_some_and(|(p, n)| n.follows(p));
        let buffer = if continuous {
            b.batch.read_buffer(&self.buffer)
        } else {
            b.batch.overwrite_buffer(&self.buffer)
        }
        .map(NativeShaderResource)
        .map_err(NativeError::Recording)?;
        if let Some(clear) = if continuous {
            self.clear_orca.as_ref()
        } else {
            Some(&self.clear_all)
        } {
            b.record(clear, &[buffer])?;
        }
        Ok(buffer)
    }
    pub fn resolve(&self, b: &mut NativeShaderBatch, buffer: NativeShaderResource) -> Result<()> {
        if let Some(resolve) = &self.resolve {
            b.record(resolve, &[buffer])?;
        }
        Ok(())
    }
    pub fn publish(&mut self, stamp: Option<Stamp>) {
        self.last = stamp;
    }
}

#[test]
fn frame_cache_capacity_handles_padding_and_device_limits() {
    let capacity = |seeds, limit| Layout::new(CacheKind::Orca, seeds, limit).map(|l| l.slots);
    assert_eq!(capacity(1, u32::MAX).unwrap(), 8);
    assert_eq!(capacity(6, u32::MAX).unwrap(), 64);
    assert_eq!(capacity(129600, u32::MAX).unwrap(), 1 << 20);
    assert_eq!(capacity(518400, 128 << 20).unwrap(), 1 << 22);
    assert_eq!(capacity(518400, 16 << 20).unwrap(), 1 << 19);
    assert!(capacity(0, u32::MAX).is_err());
    assert!(capacity(16, ORCA_BYTES * 7).is_err());
    for (kind, stride) in [
        (CacheKind::Orca, 24),
        (CacheKind::Sharc, 40),
        (CacheKind::Both, 64),
    ] {
        for n in [1, 256, 82944, 129600, u32::MAX] {
            let layout = Layout::new(kind, n, u32::MAX).unwrap();
            assert!(layout.slots.is_power_of_two());
            assert_eq!(layout.bytes(), layout.slots * stride);
            assert_eq!(layout.bytes() % 16, 0);
            assert!(layout.bytes() <= 128 << 20);
            assert_eq!(layout.orca_bytes() == 0, kind == CacheKind::Sharc);
        }
        assert!(Layout::new(kind, 1, 7 * stride).is_err());
    }
}

#[test]
#[cfg(any(feature = "dx12", feature = "vulkan"))]
fn frame_cache_sharc_resolve_preserves_orca_and_evicts_stale_or_overflowing_slots() -> Result<()> {
    let ctx = crate::scene3d::lifetime_tests::context()?;
    for kind in [CacheKind::Sharc, CacheKind::Both] {
        let layout = Layout::new(kind, 1, u32::MAX)?;
        let base = layout.orca_bytes() as usize / 4;
        let mut words = vec![0u32; layout.bytes() as usize / 4];
        words[..base].fill(0x0123_4567);
        let slots = &mut words[base..];
        // Slot 0 blends two fresh samples with two earlier observations.
        slots[..10].copy_from_slice(&[
            1,
            6 << 16,
            2 << 16,
            0,
            2,
            0,
            1f32.to_bits(),
            1f32.to_bits(),
            0,
            2,
        ]);
        // One frame short of expiry, expired, overflowed, and capped.
        for (n, age) in [(1, 14), (2, 15), (3, 0), (4, 0)] {
            slots[10 * n] = n as u32;
            slots[10 * n + 6] = 1f32.to_bits();
            slots[10 * n + 9] = (age << 16) | 32;
        }
        slots[35] = 1;
        slots[44] = 1;
        let mut batch = NativeShaderBatch::new(&ctx);
        let grid = batch.buffer(bytemuck::cast_slice(&words).to_vec())?;
        batch.record(&layout.resolve()?, &[grid])?;
        batch
            .batch
            .readback(grid.0)
            .map_err(NativeError::Recording)?;
        let data = ctx.submit_compute(&batch.batch)?.readback()?;
        let result: &[u32] = bytemuck::cast_slice(&data[0]);
        assert_eq!(&result[..base], &words[..base]);
        let slots = &result[base..];
        assert_eq!(
            &slots[..10],
            &[1, 0, 0, 0, 0, 0, 2f32.to_bits(), 1f32.to_bits(), 0, 4]
        );
        assert_eq!(slots[19], (15 << 16) | 32);
        assert_eq!(&slots[20..40], &[0; 20]);
        assert_eq!(slots[49], 32);
        assert_eq!(&slots[50..], &[0; 30]);
    }
    Ok(())
}
