//! ORCA and `SHaRC` share one allocation and a sparse update dispatch.
//! Only the `SHaRC` region can be imported from an earlier submission.
use super::super::{
    light::LightSet,
    radiance::{CacheKind, FrameSeeds, SHARC_BYTES},
};
use super::{NativeShaderBatch, Result, ShaderPipeline, invalid, nee_at};
use crate::scene3d::passes::dispatch;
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
    sharc: super::super::SharcTuning,
}

impl Layout {
    fn new(kind: CacheKind, seeds: u32, limit: u32, reconstruct: bool) -> Result<Self> {
        // Cap the two regions together. A full bucket always falls back to tracing.
        let mut layout = Self {
            kind,
            slots: 1,
            sharc: super::super::SharcTuning::default(),
        };
        let max_slots = (limit.min(128 << 20) / layout.bytes()).min(1 << 22);
        if seeds == 0 || max_slots < 8 {
            return Err(invalid("radiance cache storage unavailable"));
        }
        let ceiling = 1u32 << max_slots.ilog2();
        // A temporal grid keeps occupied slots across multiple updates.
        // The two-level reconstruction inserts at most two slots per
        // writer. Reserve twice that before rounding or device limits.
        let factor = if kind.sharc() {
            24
        } else if reconstruct {
            4
        } else {
            8
        };
        layout.slots = seeds
            .saturating_mul(factor)
            .max(8)
            .min(ceiling)
            .next_power_of_two();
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
    fn resolve(self, pass: Resolve) -> Result<ShaderPipeline> {
        let w = self.slots.min(1024);
        let source = format!(
            "#define TI_SHARC_BASE {}u\n#define TI_SHARC_WIDTH {w}u\n#define TI_SHARC_SLOTS {}u\n#define TI_RC_MOVING {}\n#define TI_RC_PUBLISH {}\n#define TI_RC_ACCUMULATION {}u\n#define TI_RC_IDLE {}u\nRWByteAddressBuffer frame_grid:register(u0);\n{}\n{}",
            self.orca_bytes(),
            self.slots,
            u32::from(pass == Resolve::Moving),
            u32::from(pass == Resolve::Publish),
            self.sharc.accumulation,
            self.sharc.max_idle,
            include_str!("../../../../../shaders/sampling/scene/sharc_grid.hlsli"),
            include_str!("../../../../../shaders/sampling/scene/sharc_resolve.hlsl")
        );
        let mut inputs = vec![R::Buffer];
        let mut bindings = vec![(0, "frame_grid", B::ReadWriteBuffer)];
        if pass == Resolve::Moving {
            inputs.push(R::Buffer);
            bindings.push((1, "eyes", B::ReadBuffer));
        }
        super::super::super::gpu::program(
            ShaderSources {
                hlsl: Some(source),
                metal: None,
            },
            "sharc_resolve",
            [w, self.slots / w],
            &inputs,
            bindings,
        )
        .map_err(|e| invalid(&e.to_string()))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Resolve {
    Static,
    Moving,
    Publish,
}

fn clear(bytes: u32) -> Result<ShaderPipeline> {
    // Each pair of equal-size slots covers an integral number of uint4 stores.
    let stores = bytes / 16;
    let w = 1u32 << stores.trailing_zeros().min(10);
    crate::scene3d::passes::buffers::clear_buckets([w, stores / w])
}

pub(super) struct Stamp {
    camera: nee_at::Stamp,
    eye: [f32; 4],
    lights: Weak<LightSet>,
    scene: Weak<()>,
}
impl Stamp {
    pub fn new(
        camera: nee_at::Stamp,
        eye: [f32; 4],
        lights: &Rc<LightSet>,
        scene: &Rc<()>,
    ) -> Self {
        Self {
            camera,
            eye,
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

pub(in crate::native::scene3d::sampling::scene) struct Grid {
    buffer: Buffer,
    layout: Layout,
    clear_all: ShaderPipeline,
    clear_orca: Option<ShaderPipeline>,
    resolve: Option<[ShaderPipeline; 3]>,
    last: Option<Stamp>,
}
impl Grid {
    pub fn prepare<'a>(
        current: &'a mut Option<Self>,
        adapter: &Adapter,
        seeds: FrameSeeds,
        reconstruct: bool,
        sharc: super::super::SharcTuning,
    ) -> Result<&'a Self> {
        let mut layout = Layout::new(
            seeds.kind,
            seeds.count,
            adapter.limits().storage_buffer_bytes,
            reconstruct,
        )?;
        if seeds.kind.sharc() {
            layout.sharc = sharc;
        }
        if current.as_ref().is_none_or(|g| g.layout != layout) {
            *current = Some(Self {
                buffer: Buffer::new(adapter, layout.bytes() as usize)
                    .map_err(NativeError::Recording)?,
                layout,
                clear_all: clear(layout.bytes())?,
                clear_orca: (seeds.kind == CacheKind::Both)
                    .then(|| clear(layout.orca_bytes()))
                    .transpose()?,
                resolve: if seeds.kind.sharc() {
                    Some([
                        layout.resolve(Resolve::Static)?,
                        layout.resolve(Resolve::Moving)?,
                        layout.resolve(Resolve::Publish)?,
                    ])
                } else {
                    None
                },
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
    pub(super) fn bind(
        &self,
        b: &mut NativeShaderBatch,
        next: Option<&Stamp>,
    ) -> Result<NativeShaderResource> {
        let continuous = self
            .last
            .as_ref()
            .zip(next)
            .is_some_and(|(p, n)| n.follows(p));
        self.bind_frame(b, continuous)
    }

    pub fn bind_frame(
        &self,
        b: &mut NativeShaderBatch,
        continuous: bool,
    ) -> Result<NativeShaderResource> {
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
            dispatch(b, clear, &[buffer])?;
        }
        Ok(buffer)
    }
    pub(super) fn resolve(
        &self,
        b: &mut NativeShaderBatch,
        buffer: NativeShaderResource,
        next: Option<&Stamp>,
    ) -> Result<()> {
        let eyes = next
            .zip(self.last.as_ref())
            .filter(|(n, p)| n.follows(p))
            .map(|(n, p)| [n.eye, p.eye]);
        self.resolve_frame(b, buffer, eyes)
    }

    pub fn resolve_frame(
        &self,
        b: &mut NativeShaderBatch,
        buffer: NativeShaderResource,
        eyes: Option<[[f32; 4]; 2]>,
    ) -> Result<()> {
        if self.record_resolve(b, buffer, eyes)? {
            self.record_publish(b, buffer)?;
        }
        Ok(())
    }
    /// Returns whether this dispatch moved the cache and needs publication.
    pub fn record_resolve(
        &self,
        b: &mut NativeShaderBatch,
        buffer: NativeShaderResource,
        eyes: Option<[[f32; 4]; 2]>,
    ) -> Result<bool> {
        let Some([still, moving, _]) = &self.resolve else {
            return Ok(false);
        };
        if let Some(eyes) = eyes.filter(|[now, previous]| {
            (0..3).map(|i| (now[i] - previous[i]).powi(2)).sum::<f32>() > 1e-6
        }) {
            let eyes = b.buffer(bytemuck::bytes_of(&eyes).to_vec())?;
            dispatch(b, moving, &[buffer, eyes])?;
            Ok(true)
        } else {
            dispatch(b, still, &[buffer])?;
            Ok(false)
        }
    }
    pub fn record_publish(
        &self,
        b: &mut NativeShaderBatch,
        buffer: NativeShaderResource,
    ) -> Result<()> {
        let [_, _, publish] = self
            .resolve
            .as_ref()
            .ok_or_else(|| invalid("missing cache publication"))?;
        dispatch(b, publish, &[buffer])
    }
    pub(super) fn publish(&mut self, stamp: Option<Stamp>) {
        self.last = stamp;
    }
}

#[test]
#[cfg(any(feature = "dx12", feature = "vulkan"))]
fn orca_seed_ownership_partitions_ragged_rows_once() -> Result<()> {
    // Five cells over two rows. Fix the rotating choice at the first pixel,
    // so the stronger candidate is always the last. A tie keeps the first.
    let ctx = crate::scene3d::lifetime_tests::context()?;
    let mut batch = NativeShaderBatch::new(&ctx);
    let mut records = [0u32; 21 * 6];
    for i in [6, 15, 17, 20] {
        records[6 * i + 5] = 1f32.to_bits();
    }
    let buffer = batch.buffer(bytemuck::cast_slice(&records).to_vec())?;
    for seed in [1, 0] {
        let source = format!(
            r#"
#define TI_ORCA_RECONSTRUCT 1
#define TI_FRAME_SEED {seed}
#define TI_RAW(i) uint4(5,2,0,0)
RWByteAddressBuffer nee_output:register(u0);
struct Params {{ uint4 region; }};
static const Params settings={{uint4(7,3,0,0)}};
uint ti_pcg(uint x){{return 0u;}}
uint ti_at_pixel(uint2 p){{return 24u*(p.y*7u+p.x);}}
{}
[numthreads(8,8,1)]
void test_seed(uint2 p:SV_DispatchThreadID){{
    if(ti_frame_pixel(p))nee_output.InterlockedAdd(ti_at_pixel(p),1u+TI_FRAME_SEED);
}}
"#,
            include_str!("../../../../../shaders/sampling/scene/frame_cache.hlsli")
        );
        let pass = super::super::super::gpu::program(
            ShaderSources {
                hlsl: Some(source),
                metal: None,
            },
            "test_seed",
            [7, 3],
            &[R::Buffer],
            vec![(0, "nee_output", B::ReadWriteBuffer)],
        )
        .map_err(|e| invalid(&e.to_string()))?;
        batch.record(&pass, &[buffer])?;
    }
    batch
        .batch
        .readback(buffer.0)
        .map_err(NativeError::Recording)?;
    let data = ctx.submit_compute(&batch.batch)?.readback()?;
    let result: &[u32] = bytemuck::cast_slice(&data[0]);
    for (i, pixel) in result.chunks_exact(6).enumerate() {
        let selected = [0, 6, 15, 17, 20].contains(&i);
        assert_eq!(pixel[0], if selected { 2 } else { 1 }, "pixel {i}");
        assert_eq!(pixel[5] == u32::MAX, selected);
    }
    Ok(())
}

#[test]
fn frame_cache_capacity_handles_padding_and_device_limits() {
    let capacity =
        |seeds, limit| Layout::new(CacheKind::Orca, seeds, limit, false).map(|l| l.slots);
    let compact = |n| {
        Layout::new(CacheKind::Orca, n, u32::MAX, true)
            .unwrap()
            .slots
    };
    assert_eq!(compact(1), 8);
    assert_eq!(compact(129600), 1 << 19);
    assert_eq!(compact(u32::MAX), 1 << 22);
    assert_eq!(capacity(1, u32::MAX).unwrap(), 8);
    assert_eq!(capacity(6, u32::MAX).unwrap(), 64);
    assert_eq!(capacity(129600, u32::MAX).unwrap(), 1 << 20);
    assert_eq!(capacity(518400, 128 << 20).unwrap(), 1 << 22);
    assert_eq!(capacity(518400, 16 << 20).unwrap(), 1 << 19);
    assert!(capacity(0, u32::MAX).is_err());
    assert!(capacity(16, ORCA_BYTES * 7).is_err());
    let updates = super::super::radiance::RadianceCache::Sharc
        .frame_seeds([1920, 1080])
        .unwrap()
        .unwrap();
    assert_eq!(
        Layout::new(updates.kind, updates.count, u32::MAX, false)
            .unwrap()
            .bytes(),
        40 << 20
    );
    for (kind, stride) in [
        (CacheKind::Orca, 24),
        (CacheKind::Sharc, 40),
        (CacheKind::Both, 64),
    ] {
        for n in [1, 256, 82944, 129600, u32::MAX] {
            let layout = Layout::new(kind, n, u32::MAX, false).unwrap();
            assert!(layout.slots.is_power_of_two());
            assert_eq!(layout.bytes(), layout.slots * stride);
            assert_eq!(layout.bytes() % 16, 0);
            assert!(layout.bytes() <= 128 << 20);
            assert_eq!(layout.orca_bytes() == 0, kind == CacheKind::Sharc);
        }
        assert!(Layout::new(kind, 1, 7 * stride, false).is_err());
    }
}

#[test]
#[cfg(any(feature = "dx12", feature = "vulkan"))]
fn frame_cache_sharc_resolve_preserves_orca_and_evicts_stale_or_overflowing_slots() -> Result<()> {
    let ctx = crate::scene3d::lifetime_tests::context()?;
    for kind in [CacheKind::Sharc, CacheKind::Both] {
        let layout = Layout::new(kind, 1, u32::MAX, false)?;
        let base = layout.orca_bytes() as usize / 4;
        let n = layout.slots as usize;
        let mut words = vec![0u32; layout.bytes() as usize / 4];
        words[..base].fill(0x0123_4567);
        let sums = base + 2 * n;
        let hist = sums + 4 * n;
        for i in 0..5 {
            words[base + 2 * i] = i as u32 + 1;
        }
        // Two fresh samples with red sum 6 and two old ones with mean 1.
        words[sums..sums + 4].copy_from_slice(&[6 << 16, 2 << 16, 0, 2]);
        words[hist..hist + 4].copy_from_slice(&[0x3c003c00, 0x40000000, 1, 0]);
        for (i, age) in [(1, 62), (2, 63), (3, 0), (4, 0)] {
            words[hist + 4 * i + 1] = 0x50000000; // 32 effective samples
            words[hist + 4 * i + 2] = (age << 16) | 10;
        }
        words[sums + 4 * 3 + 3] = 1 << 31;
        words[sums + 4 * 4 + 3] = 1;
        let mut batch = NativeShaderBatch::new(&ctx);
        let grid = batch.buffer(bytemuck::cast_slice(&words).to_vec())?;
        batch.record(&layout.resolve(Resolve::Static)?, &[grid])?;
        batch
            .batch
            .readback(grid.0)
            .map_err(NativeError::Recording)?;
        let data = ctx.submit_compute(&batch.batch)?.readback()?;
        let result: &[u32] = bytemuck::cast_slice(&data[0]);
        assert_eq!(&result[..base], &words[..base]);
        assert!(result[sums..hist].iter().all(|v| *v == 0));
        assert_eq!(&result[base + 4..base + 8], &[0; 4]);
        let slots = &result[hist..];
        assert_eq!(&slots[..4], &[0x3c004000, 0x44000000, 2, 0]);
        assert_eq!(slots[6], (63 << 16) | 11);
        assert_eq!(&slots[8..16], &[0; 8]);
        assert_eq!(slots[18], 10);
        assert!(slots[20..].iter().all(|v| *v == 0));
    }
    Ok(())
}

#[cfg(all(test, any(feature = "dx12", feature = "vulkan")))]
fn update_probe(body: &str) -> Result<ShaderPipeline> {
    let source = format!(
        "#define TI_SHARC_BASE 0u\n#define TI_SHARC_SLOTS 8u\n#define TI_FRAME_SEED 1\n#define TI_RAW(i) uint4(0,0,0,0)\nRWByteAddressBuffer frame_grid:register(u0);\nfloat ti_luma(float3 rgb){{return dot(rgb,float3(0.2126f,0.7152f,0.0722f));}}\n{}\n{}\n{body}",
        include_str!("../../../../../shaders/sampling/scene/sharc_grid.hlsli"),
        include_str!("../../../../../shaders/sampling/scene/sharc.hlsli"),
    );
    super::super::super::gpu::program(
        ShaderSources {
            hlsl: Some(source),
            metal: None,
        },
        "test_update",
        [1, 1],
        &[R::Buffer],
        vec![(0, "frame_grid", B::ReadWriteBuffer)],
    )
    .map_err(|e| invalid(&e.to_string()))
}

#[test]
#[cfg(any(feature = "dx12", feature = "vulkan"))]
fn frame_cache_sharc_limits_outliers_in_scene_units_and_preserves_the_meter() -> Result<()> {
    let ctx = crate::scene3d::lifetime_tests::context()?;
    let layout = Layout {
        kind: CacheKind::Sharc,
        slots: 8,
        sharc: super::super::SharcTuning::default(),
    };
    let update = update_probe(
        r#"
[numthreads(8,8,1)]
void test_update(uint2 p:SV_DispatchThreadID){
    if(any(p))return;
    // The final key is reserved, even if all seven usable entries collide.
    [loop]for(uint i=0;i<8;i++){
        uint id=ti_rc_insert(ti_rc_key(int3(i,0,0),1u,0u));
        if(id!=(i<7?i:~0u))return;
    }
    TiRcUpdate u=ti_rc_begin();
    if(u.limit==65536.0f){
        ti_rc_measure(asfloat(frame_grid.Load(ti_rc_history(1u)+12u)));
    }else{
        u.current=0u;
        // An outlier must keep its color ratios, even before demodulation.
        u.arrival=float3(0.5f,1,1);
        ti_rc_contribute(u,float3(2048,1024,512));
    }
}
"#,
    )?;
    let resolve = layout.resolve(Resolve::Static)?;
    let mut first = 0.;
    for scale in [1.0_f32, 8.] {
        let mut batch = NativeShaderBatch::new(&ctx);
        let mut words = vec![0u32; 80];
        words[48 + 7] = (scale / 128.).to_bits();
        let grid = batch.buffer(bytemuck::cast_slice(&words).to_vec())?;
        batch.record(&update, &[grid])?;
        batch.record(&resolve, &[grid])?;
        batch.record(&update, &[grid])?;
        batch
            .batch
            .readback(grid.0)
            .map_err(NativeError::Recording)?;
        let data = ctx.submit_compute(&batch.batch)?.readback()?;
        let result: &[u32] = bytemuck::cast_slice(&data[0]);
        let limit = f32::from_bits(result[76]);
        assert!((limit / scale - 500. / (128. * 0.18_f32.sqrt())).abs() < 0.001);
        assert_eq!(&result[77..], &[0; 3]);
        assert_eq!(result[19], 1);
        let r = result[16] as f32 / 131_072.;
        let g = result[17] as f32 / 65_536.;
        let b = result[18] as f32 / 65_536.;
        assert!((r - 2. * g).abs() < 0.001 && (g - 2. * b).abs() < 0.001);
        assert!(((r + g + b) / 3. - limit).abs() < 0.001);
        if scale == 1. {
            first = r;
        } else {
            assert!((r - scale * first).abs() < 0.001);
        }
    }
    Ok(())
}

#[test]
#[cfg(any(feature = "dx12", feature = "vulkan"))]
fn frame_cache_sharc_keeps_emission_out_of_the_local_material_response() -> Result<()> {
    let ctx = crate::scene3d::lifetime_tests::context()?;
    let update = update_probe(
        r#"
[numthreads(8,8,1)]
void test_update(uint2 p:SV_DispatchThreadID){
    if(any(p))return;
    float3 pos=float3(-3.0f,0,0),n=float3(0,0,1);
    uint level=ti_rc_level(pos);
    uint2 key=ti_rc_surface(pos,n,level);
    if(level!=1u || ti_rc_level(pos*2)!=2u || any(key!=ti_rc_key(int3(-96,0,0),level,0)))return;
    if(any(ti_rc_surface(float3(100000,0,0),n,level)))return;
    TiRcUpdate u=ti_rc_begin();
    u.current=ti_rc_insert(key);
    ti_rc_contribute(u,1.0f);
    ti_rc_advance(u,0.5f);
    // Opposite faces must never share a slot. Three units of emission
    // belong to the preceding vertex, while two are reflected here.
    u.current=ti_rc_insert(ti_rc_surface(pos,-n,level));
    u.beforeDirect=3.0f;
    u.arrival=float3(0.25f,0.5f,1);
    ti_rc_contribute(u,5.0f);
}
"#,
    )?;
    let mut batch = NativeShaderBatch::new(&ctx);
    let grid = batch.buffer(vec![0; (8 * SHARC_BYTES) as usize])?;
    batch.record(&update, &[grid])?;
    batch
        .batch
        .readback(grid.0)
        .map_err(NativeError::Recording)?;
    let data = ctx.submit_compute(&batch.batch)?.readback()?;
    let words: &[u32] = bytemuck::cast_slice(&data[0]);
    let upstream = 7 << 15;
    assert_eq!(&words[16..20], &[upstream, upstream, upstream, 1]);
    assert_eq!(&words[20..24], &[8 << 16, 4 << 16, 2 << 16, 1]);
    Ok(())
}

#[test]
#[cfg(any(feature = "dx12", feature = "vulkan"))]
fn frame_cache_sharc_propagates_three_segments_and_blends_only_on_motion() -> Result<()> {
    let ctx = crate::scene3d::lifetime_tests::context()?;
    let layout = Layout {
        kind: CacheKind::Sharc,
        slots: 8,
        sharc: super::super::SharcTuning::default(),
    };
    let update = update_probe(
        r#"
[numthreads(8,8,1)]
void test_update(uint2 p:SV_DispatchThreadID){
    if(any(p))return;
    TiRcUpdate u=ti_rc_begin();
    // Three shaded hits followed by an environment miss.
    [unroll]for(uint j=0u;j<3u;++j){
        u.current=ti_rc_insert(ti_rc_key(int3(-1,0,0),j+1u,0u));
        ti_rc_contribute(u,2.0f);
        ti_rc_advance(u,0.5f);
    }
    ti_rc_contribute(u,8.0f);
}
"#,
    )?;
    for moving in [false, true] {
        let mut batch = NativeShaderBatch::new(&ctx);
        let mut words = vec![0u32; 80];
        // Previous coarser level with radiance 4 and one observation.
        words[48 + 4..48 + 8].copy_from_slice(&[0x44004400, 0x3c004400, 1, 0]);
        let grid = batch.buffer(bytemuck::cast_slice(&words).to_vec())?;
        batch.record(&update, &[grid])?;
        if moving {
            let eyes =
                batch.buffer(bytemuck::bytes_of(&[0f32, 0., 0., 0., 10., 0., 0., 0.]).to_vec())?;
            batch.record(&layout.resolve(Resolve::Moving)?, &[grid, eyes])?;
            batch.record(&layout.resolve(Resolve::Publish)?, &[grid])?;
        } else {
            batch.record(&layout.resolve(Resolve::Static)?, &[grid])?;
        }
        batch
            .batch
            .readback(grid.0)
            .map_err(NativeError::Recording)?;
        let data = ctx.submit_compute(&batch.batch)?.readback()?;
        let result: &[u32] = bytemuck::cast_slice(&data[0]);
        let history = &result[48..];
        // At level 1 the complete suffix is 2 + 1 + 0.5 + 1 = 4.5.
        // Blending with level 2 from the previous frame gives 4.25.
        assert_eq!(history[0], if moving { 0x44404440 } else { 0x44804480 });
        assert_eq!(history[1] >> 16, if moving { 0x4000 } else { 0x3c00 });
        assert_eq!(history[4], 0x44804480); // (2 + 1 + 2 + 4) / 2
        assert_eq!(history[8], 0x46004600); // 2 + 4
    }
    Ok(())
}
