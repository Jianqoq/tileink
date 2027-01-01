//! Per-view feedback, never radiance. The two banks are swapped only after
//! successful submission. A bank ends with tile lists, votes and an integer global sampling table.
use super::super::light::{EmitterKeys, LightSet};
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
    surface: Weak<()>,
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
            surface: Rc::downgrade(&primary.palette()?.surface_revision),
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
        // Radiance caches need both light and surface continuity.
        self.palette.ptr_eq(&prior.palette) && self.follows_surface(prior)
    }
    fn follows_surface(&self, prior: &Self) -> bool {
        self.serial == prior.serial.wrapping_add(1)
            && self.frame == prior.frame.wrapping_add(1)
            && self.stream.ptr_eq(&prior.stream)
            && self.surface.ptr_eq(&prior.surface)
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
    feedback_kernel(size, entry, false, false)
}

const VOTE_STRIPES: u32 = 32;

const fn striped_votes([w, h]: [u32; 2], lights: u32) -> bool {
    // Each light and the total get a row of 32 counters. The neighborhood
    // dispatch clears them using its first 16 columns on that row.
    lights <= 128 && w >= VOTE_STRIPES && h.div_ceil(2) > lights
}

fn neighborhood_kernel(size: [u32; 2], lights: u32) -> Result<ShaderPipeline> {
    feedback_kernel(
        size.map(|d| d.div_ceil(2)),
        "nee_neighborhood",
        false,
        striped_votes(size, lights),
    )
}

fn reduce_kernel(size: [u32; 2], lights: u32) -> Result<ShaderPipeline> {
    feedback_kernel(
        size.map(|d| d + 7),
        "nee_reduce",
        lights <= 128,
        striped_votes(size, lights),
    )
}

fn feedback_kernel(
    size: [u32; 2],
    entry: &'static str,
    indexed_tile_mass: bool,
    striped_votes: bool,
) -> Result<ShaderPipeline> {
    let mut kinds = vec![R::Buffer, R::Buffer];
    let mut bindings = vec![
        (0, "limits", B::Uniform(48)),
        (1, "records", B::ReadWriteBuffer),
    ];
    if entry == "nee_remap" {
        kinds.extend([R::Buffer, R::Buffer]);
        bindings.extend([(2, "history", B::ReadBuffer), (3, "mapping", B::ReadBuffer)]);
    }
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
    let body = if entry == "nee_remap" {
        include_str!("../../../../../shaders/sampling/scene/nee_remap.hlsli")
    } else if matches!(entry, "nee_neighborhood" | "nee_reduce") {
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
#define TI_AT_INDEXED_REDUCTION {}
#define TI_AT_STRIPED_VOTES {}
#define TI_AT_VOTE_STRIPES {VOTE_STRIPES}u
{layout}
{address}
{body}
",
        u32::from(indexed_tile_mass),
        u32::from(striped_votes)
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

// Votes are one-based. A zero in either direction means the emitter did
// not survive this edit. Never assume equal key counts mean equal identity.
fn key_map(old: &EmitterKeys, before: u32, new: &EmitterKeys, after: u32) -> Vec<u32> {
    debug_assert_eq!(old.analytic, new.analytic);
    let mut map = vec![0; 1 + before as usize + after as usize];
    map[0] = before;
    let (forward, reverse) = map[1..].split_at_mut(before as usize);
    let mut keep = |src: std::ops::Range<u32>, dst: std::ops::Range<u32>| {
        if src.len() == dst.len() {
            for (i, j) in src.zip(dst) {
                forward[i as usize] = j + 1;
                reverse[j as usize] = i + 1;
            }
        }
    };
    keep(0..old.analytic, 0..new.analytic);
    let offsets: std::collections::HashMap<_, _> = old.meshes.iter().cloned().collect();
    for (id, range) in &new.meshes {
        if let Some(previous) = offsets.get(id) {
            keep(previous.clone(), range.clone());
        }
    }
    let sky = |k: &EmitterKeys| k.meshes.last().map_or(k.analytic, |(_, range)| range.end);
    keep(sky(old)..before, sky(new)..after);
    map
}

struct Rekey {
    previous: Buffer,
    mapping: Vec<u32>,
    shader: ShaderPipeline,
}

pub(super) struct History {
    keys: Rc<EmitterKeys>,
    rekey: Option<Rekey>,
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
        set: &LightSet,
        stamp: &Stamp,
    ) -> Result<bool> {
        let lights = set.active;
        let current = active.as_ref().filter(|h| h.size == size);
        if let Some(h) = current.filter(|h| h.lights == lights && h.keys == set.keys) {
            return Ok(h.last.as_ref().is_some_and(|s| stamp.follows_surface(s)));
        }
        let bytes = bank_bytes(size, lights, adapter.limits().storage_buffer_bytes)?;
        let allocate = || Buffer::new(adapter, bytes as usize).map_err(NativeError::Recording);
        // A light edit can move a surviving instance to a new compact slot.
        // Preserve only proposal votes. All energy, visibility and current
        // proposal probabilities come from the new scene.
        let (rekey, index) = if let Some(h) = current
            && h.keys.analytic == set.keys.analytic
            && h.last.as_ref().is_some_and(|s| stamp.follows_surface(s))
        {
            let remap = Rekey {
                previous: h.banks[0].clone(),
                mapping: key_map(&h.keys, h.lights, &set.keys, lights),
                shader: kernel(size, "nee_remap")?,
            };
            (Some(remap), h.index)
        } else {
            (None, 0)
        };
        let continued = rekey.is_some();
        *active = Some(Self {
            keys: Rc::clone(&set.keys),
            rekey,
            size,
            lights,
            bytes,
            clear: kernel(
                [1024, (lights * 4).min(262_144).div_ceil(1024)],
                "nee_clear",
            )?,
            counts: feedback_kernel(
                [1024, lights.div_ceil(1024)],
                "nee_counts",
                false,
                striped_votes(size, lights),
            )?,
            offsets: kernel([1, 1], "nee_offsets")?,
            fill: kernel([1024, lights.div_ceil(1024)], "nee_fill")?,
            neighborhood: neighborhood_kernel(size, lights)?,
            reduce: reduce_kernel(size, lights)?,
            banks: [allocate()?, allocate()?],
            last: None,
            index,
        });
        Ok(continued)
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
        let [w, h] = self.size;
        let params = |frame| {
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
            .to_vec()
        };
        let prior = if let Some(rekey) = &self.rekey
            && raw[18][0] != 0
        {
            // Rebuild the local table and its exact multiplicities from the
            // rekeyed votes, using the previous frame's tile origin.
            let source = NativeShaderResource(
                b.batch
                    .read_buffer(&rekey.previous)
                    .map_err(NativeError::Recording)?,
            );
            let prior = NativeShaderResource(
                b.batch
                    .overwrite_buffer(&self.banks[0])
                    .map_err(NativeError::Recording)?,
            );
            let previous = b.buffer(params(frame.wrapping_sub(1)))?;
            let mapping = b.buffer(bytemuck::cast_slice(&rekey.mapping).to_vec())?;
            b.record(&rekey.shader, &[previous, prior, source, mapping])?;
            self.finish(b, prior, previous)?;
            prior
        } else if self.last.is_some() {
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
        let config = b.buffer(params(frame))?;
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
        self.rekey = None;
        self.banks.swap(0, 1);
        self.last = Some(stamp);
    }
}

#[test]
fn nee_at_rekey_respects_primitive_offsets_and_replacements_of_equal_size() {
    let a = EmitterKeys {
        analytic: 2,
        meshes: vec![(20, 2..4), (30, 4..7), (40, 7..8)],
    };
    let b = EmitterKeys {
        analytic: 2,
        meshes: vec![(40, 2..3), (50, 3..5), (30, 5..8)],
    };
    let map = key_map(&a, 10, &b, 10);
    assert_eq!(&map[..11], &[10, 1, 2, 0, 0, 6, 7, 8, 3, 9, 10]);
    assert_eq!(&map[11..], &[1, 2, 8, 0, 0, 5, 6, 7, 9, 10]);
    // A different primitive count or sky partition cannot reuse individual votes.
    let c = EmitterKeys {
        analytic: 2,
        meshes: vec![(30, 2..4)],
    };
    let map = key_map(&a, 10, &c, 5);
    assert_eq!(&map[1..11], &[1, 2, 0, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(&map[11..], &[1, 2, 0, 0, 0]);
}

#[test]
fn nee_at_rekey_preserves_only_surviving_votes_across_table_sizes() -> Result<()> {
    let ctx = crate::scene3d::lifetime_tests::context()?;
    if !super::SamplingDevice::new(&ctx).supports_ray_queries() {
        return Ok(());
    }
    // Keep a two-triangle lamp when the light list crosses into the indexed
    // tile layout. Global-only votes stay global and the sky suffix moves.
    let old = EmitterKeys {
        analytic: 1,
        meshes: vec![(11, 1..126), (12, 126..128)],
    };
    let new = EmitterKeys {
        analytic: 1,
        meshes: vec![(12, 1..3), (13, 3..4)],
    };
    const BEFORE: u32 = 129;
    let map = key_map(&old, BEFORE, &new, 5);
    let size = [3, 2];
    let mut before = vec![0u32; bank_bytes(size, BEFORE, u32::MAX)? as usize / 4];
    let bins = 6 * 6 + 2 * 2 * 128;
    let old_tags = bins + (3 * BEFORE + 2 + BEFORE.div_ceil(64)) as usize;
    const FAR: u32 = 1 << 31;
    for (i, key) in [127u32, 1, 15, FAR | 128, BEFORE, 0]
        .into_iter()
        .enumerate()
    {
        before[6 * i..6 * i + 4].copy_from_slice(&[37, 123, key, 1f32.to_bits()]);
    }
    for i in 0..BEFORE as usize {
        before[old_tags + i] = 1000 + i as u32;
    }
    let mut batch = NativeShaderBatch::new(&ctx);
    let prior = batch.buffer(bytemuck::cast_slice(&before).to_vec())?;
    let out = batch.buffer(vec![0; bank_bytes(size, 5, u32::MAX)? as usize])?;
    let mapping = batch.buffer(bytemuck::cast_slice(&map).to_vec())?;
    let params =
        batch.buffer(bytemuck::cast_slice(&[3u32, 2, 5, 2, 8, 1, 0, 1, 0, 0, 0, 0]).to_vec())?;
    batch.record(&kernel(size, "nee_remap")?, &[params, out, prior, mapping])?;
    batch.record(&kernel([2, 1], "nee_neighborhood")?, &[params, out])?;
    batch.record(&reduce_kernel(size, 5)?, &[params, out])?;
    batch
        .batch
        .readback(out.0)
        .map_err(NativeError::Recording)?;
    let data = ctx.submit_compute(&batch.batch)?.readback()?;
    let words: &[u32] = bytemuck::cast_slice(&data[0]);
    for (i, key) in [2, 1, 0, FAR | 3, 5, 0].into_iter().enumerate() {
        let weight = if key == 0 { 0 } else { 1f32.to_bits() };
        assert_eq!(&words[6 * i..6 * i + 4], &[37, 123, key, weight]);
    }
    assert_eq!(&words[bins..bins + 6], &[4, 1, 1, 1, 0, 1]);
    let tags = bins + 3 * 5 + 2 + 1;
    assert_eq!(&words[tags..tags + 5], &[1000, 1126, 1127, 0, 1128]);
    for tile in words[36..bins].chunks_exact(128) {
        assert!(tile.iter().map(|&x| x as u16).is_sorted());
        for group in tile.chunk_by(|x, y| x & 0xff00 == y & 0xff00) {
            assert!(matches!((group[0] >> 8) & 255, 1 | 3 | 5 | 7 | 9));
            assert!(group.iter().all(|&x| (x & 255) as usize == group.len()));
        }
        assert_eq!(tile[..5].iter().map(|&x| x >> 16).sum::<u32>(), 16384);
    }
    Ok(())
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
fn nee_at_shared_neighborhood_keeps_clamped_border_and_partial_workgroups() -> Result<()> {
    let ctx = crate::scene3d::lifetime_tests::context()?;
    if !super::SamplingDevice::new(&ctx).supports_ray_queries() {
        return Ok(());
    }
    let [w, h] = [19u32, 17];
    let mut bank = vec![0u32; bank_bytes([w, h], 2, u32::MAX)? as usize / 4];
    for (i, p) in bank.chunks_exact_mut(6).take((w * h) as usize).enumerate() {
        p[2] = 1;
        p[3] = ((i + 1) as f32).to_bits();
    }
    let mut batch = NativeShaderBatch::new(&ctx);
    let args = [w, h, 2, 0, 2, 0, 0, 1, 0, 0, 0, 0];
    let params = batch.buffer(bytemuck::cast_slice(&args).to_vec())?;
    let out = batch.buffer(bytemuck::cast_slice(&bank).to_vec())?;
    let shader = kernel([w.div_ceil(2), h.div_ceil(2)], "nee_neighborhood")?;
    batch.record(&shader, &[params, out])?;
    batch
        .batch
        .readback(out.0)
        .map_err(NativeError::Recording)?;
    let data = ctx.submit_compute(&batch.batch)?.readback()?;
    let words: &[u32] = bytemuck::cast_slice(&data[0]);
    for y in 0..h {
        for x in 0..w {
            let at = (6 * (y * w + x) + 4) as usize;
            if (x | y) & 1 != 0 {
                assert_eq!(&words[at..at + 2], &[0, 0]);
                continue;
            }
            let mut expected = 0f32;
            for dy in -1..=2 {
                for dx in -1..=2 {
                    let qx = x.saturating_add_signed(dx).min(w - 1);
                    let qy = y.saturating_add_signed(dy).min(h - 1);
                    let factor = if (0..2).contains(&dx) && (0..2).contains(&dy) {
                        1.
                    } else {
                        0.005
                    };
                    expected += (qy * w + qx + 1) as f32 * factor;
                }
            }
            assert_eq!(words[at], 1);
            let actual = f32::from_bits(words[at + 1]);
            assert!(
                (actual - expected).abs() <= expected * 2e-6,
                "({x},{y}): {actual} vs {expected}"
            );
        }
    }
    Ok(())
}

#[test]
fn nee_at_vote_reduction_counts_colliding_ids_once_across_shifted_edges() -> Result<()> {
    let ctx = crate::scene3d::lifetime_tests::context()?;
    if !super::SamplingDevice::new(&ctx).supports_ray_queries() {
        return Ok(());
    }
    // Cover the packed counters, shape reuse, and the first extent that
    // fits the striped counters. Include each adjacent fallback boundary.
    for (size, lights, striped) in [
        ([19u32, 11], 129, false),
        ([33, 15], 129, false),
        ([32, 257], 128, true),
        ([31, 257], 128, false),
        ([32, 256], 128, false),
        ([32, 259], 129, false),
    ] {
        assert_eq!(striped_votes(size, lights), striped);
        let pixels = (size[0] * size[1]) as usize;
        let tiles = size
            .map(|d| (d as usize + 14) / 8)
            .into_iter()
            .product::<usize>();
        let bins = 6 * pixels + 128 * tiles;
        let mut bank = vec![0u32; bank_bytes(size, lights, u32::MAX)? as usize / 4];
        let shapes = bins + 4 * lights as usize + 2 + lights.div_ceil(64) as usize;
        let spread = size[0].div_ceil(2) * size[1].div_ceil(2) >= lights;
        let stripe_word = |id: usize, stripe: u32| {
            let x = (stripe & !1) as usize + 1;
            (id * size[0] as usize + x) * 6 + 4 + (stripe & 1) as usize
        };
        // Lighting populated the shape array. No stale data may survive
        // in a reused counter, including the very last light.
        bank[shapes..shapes + 4 * lights as usize].fill(0x3f800000);
        if striped {
            for id in 0..=lights as usize {
                for stripe in 0..VOTE_STRIPES {
                    bank[stripe_word(id, stripe)] = 0x3f800000;
                }
            }
        }
        let mut expected = vec![0u32; lights as usize + 1];
        for i in 0..pixels {
            // IDs 1 and 65 share a slot in both layouts. Include the last
            // light as well as global-only and absent votes.
            let id = [1u32, 65, lights, 1, 0, 64, 128, 1, 65, 2][i % 10];
            if id != 0 {
                expected[0] += 1;
                expected[id as usize] += 1;
                bank[6 * i + 2] = id | ((i as u32 & 1) << 31);
                bank[6 * i + 3] = 1f32.to_bits();
            }
        }
        let neighborhood = neighborhood_kernel(size, lights)?;
        let reduce = reduce_kernel(size, lights)?;
        let mut batch = NativeShaderBatch::new(&ctx);
        for frame in 0..8 {
            let args = [size[0], size[1], lights, frame, lights, 0, 0, 1, 0, 0, 0, 0];
            let params = batch.buffer(bytemuck::cast_slice(&args).to_vec())?;
            let out = batch.buffer(bytemuck::cast_slice(&bank).to_vec())?;
            batch.record(&neighborhood, &[params, out])?;
            batch.record(&reduce, &[params, out])?;
            batch
                .batch
                .readback(out.0)
                .map_err(NativeError::Recording)?;
        }
        let data = ctx.submit_compute(&batch.batch)?.readback()?;
        assert_eq!(data.len(), 8);
        for (frame, buf) in data.iter().enumerate() {
            let words: &[u32] = bytemuck::cast_slice(buf);
            for (i, &count) in expected.iter().enumerate() {
                let actual = if striped {
                    (0..VOTE_STRIPES)
                        .map(|stripe| words[stripe_word(i, stripe)])
                        .sum()
                } else if spread && i != 0 {
                    words[shapes + 4 * (i - 1)]
                } else {
                    words[bins + i]
                };
                assert_eq!(actual, count, "counter {i} at {size:?}, frame {frame}");
            }
        }
    }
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
    for entry in ["nee_offsets", "nee_fill", "nee_neighborhood"] {
        batch.record(&kernel([8, 8], entry)?, &[config, next])?;
    }
    batch.record(&reduce_kernel([8, 8], 4)?, &[config, next])?;
    batch
        .batch
        .readback(next.0)
        .map_err(NativeError::Recording)?;
    let data = ctx.submit_compute(&batch.batch)?.readback()?;
    let words: &[u32] = bytemuck::cast_slice(&data[0]);
    let tiles = 64 * 6;
    let bins = tiles + 4 * 128;
    let shapes = bins + 4 * 4 + 2 + 1;
    assert_eq!(words[bins], 64);
    for i in 0..4 {
        assert_eq!(words[shapes + 4 * i], 16);
    }
    let runs = &words[bins + 6..bins + 10];
    assert_eq!(
        runs.iter().map(|n| n >> 24).collect::<Vec<_>>(),
        [1, 1, 0, 0]
    );
    let list = &words[tiles..tiles + 128];
    assert!(list.iter().map(|&x| x as u16).is_sorted());
    let light = |entry: u32| {
        let code = (entry >> 8) & 255;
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
    for group in list.chunk_by(|a, b| a & 0xff00 == b & 0xff00) {
        assert!(matches!(light(group[0]), 1 | 3 | 4));
        assert!(
            group
                .iter()
                .all(|entry| (entry & 255) as usize == group.len())
        );
    }
    for (key, &rec) in runs.iter().enumerate() {
        let width = 1 << (rec >> 24);
        let run = 2 * (key & !(width - 1)) + width;
        let repeats = list
            .iter()
            .filter(|&&x| ((x >> 8) & 255) as usize == run)
            .count();
        assert_eq!(list[key] >> 16, (128 * repeats / width) as u32);
    }
    assert_eq!(list[..4].iter().map(|&x| x >> 16).sum::<u32>(), 16384);
    Ok(())
}
