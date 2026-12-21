//! GPU evaluation of a Z-up, smooth triangular plant mesh.
//!
//! Bind source points before splitting UVs, materials or draw packets. The
//! surface pass gathers the original triangle fans to keep normals continuous.
//! Each packet can then be instanced using the same stream and motion history.
use glam::Vec3;
pub mod lod;
use tileink::{
    NativeContext, NativeError, NativeSubmission, NativeTexture, ShaderBinding,
    ShaderBindingKind as B, ShaderDispatch, ShaderKernel, ShaderPass, ShaderPipeline,
    ShaderResource, ShaderResourceKind as R, ShaderSources, ShaderTextureFormat as F,
    scene3d::{
        deform::{GpuDestination, GpuOutput, Stream, evaluate_gpu_resident},
        sampling::SamplingDevice,
    },
};
fn invalid(msg: &str) -> NativeError {
    NativeError::Recording(msg.into())
}

/// Rest position after growth and before animation, in local meters.
/// Set the arm and axis to zero on wood. Blade vertices rotate around
/// their shared anchor (position minus arm) as it follows the branch.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Point {
    pub position: [f32; 3],
    pub pendant: f32,
    pub arm: [f32; 3],
    pub axis: [f32; 3],
}

/// Time is measured in cycles, including the plant's phase offset.
#[derive(Clone, Copy, Debug)]
pub struct Wind {
    pub cycles: f32,
    pub direction_degrees: f32,
    pub strength: f32,
    pub flex: f32,
    pub flutter: f32,
}

struct Part {
    points: NativeTexture,
    surface: ShaderPipeline,
    vertices: ShaderPipeline,
    count: usize,
}

struct Intermediate {
    positions: NativeTexture,
    fans: NativeTexture,
    bend: ShaderPipeline,
}
pub struct Rig {
    limits: Option<([Vec3; 2], [f32; 2])>,
    rest: NativeTexture,
    intermediate: Option<Intermediate>,
    parts: Vec<Part>,
    envelope: Envelope,
    count: usize,
}

/// Supply compact streams in the same order as the bind maps passed to [Rig::new].
pub struct Binding<'a> {
    pub rig: &'a Rig,
    pub wind: Wind,
    pub outputs: &'a [&'a Stream],
}

struct Envelope {
    min: Vec3,
    max: Vec3,
    stem: f32,
    rotation: f32,
}

impl Envelope {
    fn bounds(&self, wind: Wind) -> [Vec3; 2] {
        let delta = self.stem * wind.strength * wind.flex;
        let r = self.rotation * (wind.strength * wind.flutter * 0.341).min(2.);
        let extent = Vec3::new(delta + r, delta + r, r);
        [self.min - extent, self.max + extent]
    }
}

fn pipeline(
    hlsl: String,
    entry: &str,
    bindings: &[(&str, B)],
    groups: [u32; 3],
    threads: u32,
) -> Result<ShaderPipeline, tileink::ShaderError> {
    let kernel = ShaderKernel::new(
        ShaderSources {
            hlsl: Some(hlsl),
            metal: None,
        },
        entry,
        [threads, 1, 1],
        bindings
            .iter()
            .enumerate()
            .map(|(index, &(name, kind))| ShaderBinding {
                slot: index as u32,
                name: name.into(),
                kind,
            })
            .collect(),
    )?;
    let resources = bindings
        .iter()
        .enumerate()
        .map(|(index, (_, kind))| ShaderResource::External {
            index,
            kind: if matches!(kind, B::Uniform(_) | B::ReadWriteBuffer) {
                R::Buffer
            } else {
                R::Texture(F::Rgba32Float)
            },
        })
        .collect();
    ShaderPipeline::new(
        resources,
        vec![ShaderPass {
            kernel,
            bindings: (0..bindings.len()).map(|i| (i as u32, i)).collect(),
            dispatch: ShaderDispatch::Groups(groups),
        }],
    )
}

fn atlas(ctx: &NativeContext, width: u32, data: &[[f32; 4]]) -> Result<NativeTexture, NativeError> {
    let size = [width, (data.len() / width as usize) as u32];
    SamplingDevice::new(ctx).upload(size, data)
}

// Two oriented neighbor pairs per texel. Offsets and point indices are
// stored as exact f32 integers, even when a fan crosses a row boundary.
fn adjacency(n: usize, faces: &[[u32; 3]]) -> Result<(Vec<u32>, Vec<[f32; 4]>), NativeError> {
    let mut offsets = vec![0u32; n + 1];
    for &i in faces.as_flattened() {
        let degree = offsets
            .get_mut(i as usize)
            .ok_or_else(|| invalid("wind face index out of range"))?;
        *degree += 1;
    }
    let mut end = 0;
    for v in &mut offsets {
        end += *v;
        *v = end;
    }
    let mut neighbors = vec![[0.; 4]; (end as usize).div_ceil(2048) * 1024];
    // Fill backwards so each per-point end becomes its start without
    // allocating another cursor array. Keep authored triangle order.
    for &[x, y, z] in faces.iter().rev() {
        for [a, b, c] in [[x, y, z], [y, z, x], [z, x, y]] {
            offsets[a as usize] -= 1;
            let i = offsets[a as usize] as usize;
            let p = (i & 1) * 2;
            neighbors[i >> 1][p..p + 2].copy_from_slice(&[b as f32, c as f32]);
        }
    }
    Ok((offsets, neighbors))
}

// Adjacent blade vertices often rotate about exactly the same axis. Keep
// one full-precision texel per run and store its integer index in arm.w.
// Use the direct layout for small or irregular sources and on size limits.
fn rest_data(
    points: &[Point],
    copies: &[u32],
) -> Result<(Vec<[f32; 4]>, Envelope, u32), NativeError> {
    let rows = (points.len() + copies.len()).div_ceil(1024);
    let mut runs = 0usize;
    let mut last = None;
    for p in points {
        if p.arm != [0.; 3] && last != Some(p.axis.map(f32::to_bits)) {
            runs += 1;
            last = Some(p.axis.map(f32::to_bits));
        }
    }
    let axis_rows = runs.div_ceil(2048);
    let (width, height) = if runs == 0 {
        (1024, rows)
    } else if 2 * axis_rows < rows && rows + axis_rows <= 16384 {
        (2048, rows + axis_rows)
    } else {
        (3072, rows)
    };
    let mut src = vec![[0.; 4]; height * width];
    let mut axes = 0;
    last = None;
    let envelope = visit_points(points, |i, pos, arm, axis| {
        let j = i / 1024 * width + i % 1024;
        src[j] = pos.extend(points[i].pendant).to_array();
        if arm != Vec3::ZERO {
            if width == 2048 {
                let key = points[i].axis.map(f32::to_bits);
                if last != Some(key) {
                    src[rows * width + axes] = axis.extend(0.).to_array();
                    axes += 1;
                    last = Some(key);
                }
                src[j + 1024] = arm.extend((axes - 1) as f32).to_array();
            } else {
                src[j + 1024] = arm.extend(0.).to_array();
                src[j + 2048] = axis.extend(0.).to_array();
            }
        }
    })?;
    // Reuse the original pivot, normalized axis and exact FP32 motion.
    // The optional axis table begins after the expanded point rows.
    for (index, &id) in copies.iter().enumerate() {
        let dst = points.len() + index;
        let id = id as usize;
        for column in (0..width).step_by(1024) {
            src[dst / 1024 * width + column + dst % 1024] =
                src[id / 1024 * width + column + id % 1024];
        }
    }
    Ok((src, envelope, width as u32))
}

fn visit_points(
    points: &[Point],
    mut visit: impl FnMut(usize, Vec3, Vec3, Vec3),
) -> Result<Envelope, NativeError> {
    let mut envelope = Envelope {
        min: Vec3::INFINITY,
        max: Vec3::NEG_INFINITY,
        stem: 0.,
        rotation: 0.,
    };
    for (i, p) in points.iter().enumerate() {
        let pos = Vec3::from(p.position);
        let arm = Vec3::from(p.arm);
        let axis = Vec3::from(p.axis);
        if !pos.is_finite()
            || !arm.is_finite()
            || !axis.is_finite()
            || !p.pendant.is_finite()
            || p.pendant < 0.
        {
            return Err(invalid("invalid wind point"));
        }
        let normalized = if arm == Vec3::ZERO {
            Vec3::ZERO
        } else {
            axis.try_normalize()
                .ok_or_else(|| invalid("invalid blade axis"))?
        };
        visit(i, pos, arm, normalized);
        let h = (pos.z - arm.z - 0.18).max(0.);
        let sway = h * h * 0.0024 + p.pendant * 0.078;
        let gust = h * 0.0038 + p.pendant * 0.078 * 0.43;
        envelope.min = envelope.min.min(pos);
        envelope.max = envelope.max.max(pos);
        envelope.stem = envelope.stem.max(1.39 * sway + gust);
        envelope.rotation = envelope.rotation.max(arm.length());
    }
    if !envelope.stem.is_finite() || !envelope.rotation.is_finite() {
        return Err(invalid("wind displacement overflow"));
    }
    Ok(envelope)
}

// A short, ordered neighborhood can travel with its destination in one
// RGBA32F texel. Six oriented pairs of 4-bit signed deltas fit in two
// exact 24-bit integers. Preserve the order used for smooth normals.
fn encode_tile(
    row: &[u32],
    offsets: &[u32],
    neighbors: &[[f32; 4]],
    ids: &mut Vec<[f32; 4]>,
    mut address: impl FnMut(u32) -> Option<u32>,
) -> Option<()> {
    let mut low = u32::MAX;
    let mut high = 0;
    let start = ids.len();
    for &point in row {
        let i = point as usize;
        let v = address(point)?;
        let begin = offsets[i];
        let count = offsets[i + 1] - begin;
        if count > 6 {
            return None;
        }
        low = low.min(v);
        high = high.max(v);
        let mut packed = [0u32; 2];
        for j in 0..count {
            let k = (begin + j) as usize;
            let pair = neighbors[k >> 1];
            for channel in 0..2 {
                let id = address(pair[2 * (k & 1) + channel] as u32)?;
                let delta = id.wrapping_sub(v).wrapping_add(8);
                if delta >= 16 {
                    return None;
                }
                low = low.min(id);
                high = high.max(id);
                packed[(j / 3) as usize] |= delta << (8 * (j % 3) + 4 * channel as u32);
            }
        }
        ids.push([v as f32, count as f32, packed[0] as f32, packed[1] as f32]);
    }
    let span = high - low + 1;
    // Decimating a blade retains its original one-ring for normals.
    // A row of 256 destinations may therefore span up to two rows of
    // source points. Keep the entire fan in shared memory if it fits.
    if span > 512 {
        return None;
    }
    for id in &mut ids[start..] {
        let index = id[0] as u32 - low;
        id[0] = low as f32;
        id[1] = (index | (span << 9) | ((id[1] as u32) << 19)) as f32;
    }
    // Padding lanes also populate shared memory before synchronizing.
    ids.resize(start + 256, [low as f32, (span << 9) as f32, 0., 0.]);
    Some(())
}

fn tiled_map(
    map: &[u32],
    offsets: &[u32],
    neighbors: &[[f32; 4]],
    copies: &mut Vec<u32>,
    limit: usize,
) -> Option<Vec<[f32; 4]>> {
    let mut ids = Vec::with_capacity(map.len().next_multiple_of(256));
    let mut local = std::collections::HashMap::new();
    let base = offsets.len() - 1;
    for row in map.chunks(256) {
        let start = ids.len();
        if encode_tile(row, offsets, neighbors, &mut ids, Some).is_some() {
            continue;
        }
        // A seam can put a single neighbour in another packet. Gather
        // only this tile's full one-rings into a contiguous rest window.
        // First use determines the local ID. Never change triangle order.
        ids.truncate(start);
        local.clear();
        encode_tile(row, offsets, neighbors, &mut ids, |source| {
            if let Some(&id) = local.get(&source) {
                return Some(id);
            }
            if copies.len() >= limit || local.len() >= 512 {
                return None;
            }
            let id = (base + copies.len()) as u32;
            local.insert(source, id);
            copies.push(source);
            Some(id)
        })?;
    }
    Some(ids)
}

impl Rig {
    /// Upload a smooth triangle mesh, animation controls and packet maps once.
    /// Maps index source points in renderer vertex order, including UV splits.
    ///
    /// # Errors
    /// Returns an error for invalid controls, topology, device or upload.
    pub fn new(
        ctx: &NativeContext,
        points: &[Point],
        faces: &[[u32; 3]],
        maps: &[&[u32]],
    ) -> Result<Self, NativeError> {
        if points.is_empty()
            || faces.is_empty()
            || maps.is_empty()
            || points.len() > 1 << 24
            || faces.len() > (1 << 25) / 3
        {
            return Err(invalid("unsupported wind mesh size"));
        }
        let count = points.len();
        let (offsets, neighbors) = adjacency(count, faces)?;
        for &map in maps {
            if map.is_empty() || map.len() > Stream::MAX_VERTICES {
                return Err(invalid("invalid wind packet size"));
            }
            for &v in map {
                let i = v as usize;
                if i >= count {
                    return Err(invalid("invalid wind point reference"));
                }
                let len = offsets[i + 1] - offsets[i];
                if len == 0 || len > 1 << 24 {
                    return Err(invalid("invalid wind triangle fan"));
                }
            }
        }
        // Even in the widest rest layout, spend fewer texels on aliases
        // than the position and fan textures they replace. Leave space
        // for the axis table and exact integer indexing in floats.
        let rows = count.div_ceil(1024);
        let available = (16384 - rows).saturating_sub(count.div_ceil(2048));
        let free_rows = (rows + neighbors.len() / 1024).saturating_sub(1) / 3;
        let limit = available.min(free_rows) * 1024;
        let mut copies = Vec::new();
        let tiled = maps
            .iter()
            .map(|map| tiled_map(map, &offsets, &neighbors, &mut copies, limit))
            .collect::<Option<Vec<_>>>();
        if tiled.is_none() {
            copies.clear();
        }
        let count = count + copies.len();
        let (data, envelope, width) = rest_data(points, &copies)?;
        let rows = count.div_ceil(1024) as u32;
        let rest = atlas(ctx, width, &data)?;
        drop(data);
        let bend_source = format!(
            "#define TI_BLADES {}\n#define TI_AXIS_TABLE {}\n{}",
            u32::from(width > 1024),
            u32::from(width == 2048),
            include_str!("wind.hlsli")
        );
        let intermediate = if tiled.is_some() {
            None
        } else {
            let positions = atlas(ctx, 1024, &vec![[0.; 4]; rows as usize * 1024])?;
            let fans = atlas(ctx, 1024, &neighbors)?;
            let bend = pipeline(
                format!("{bend_source}\n{}", include_str!("wind_position.hlsl")),
                "wind_position",
                &[
                    ("rest", B::Texture),
                    ("controls", B::Uniform(32)),
                    ("moved", B::WriteTexture(F::Rgba32Float)),
                ],
                [16, rows, 1],
                64,
            )
            .map_err(|e| invalid(&e.to_string()))?;
            Some(Intermediate {
                positions,
                fans,
                bend,
            })
        };
        drop(neighbors);
        let mut parts = Vec::with_capacity(maps.len());
        for (index, &map) in maps.iter().enumerate() {
            let mut general = Vec::new();
            let (ids, bend, bindings, threads) = if let Some(tables) = &tiled {
                (
                    &tables[index],
                    bend_source.as_str(),
                    [("rest", B::Texture), ("controls", B::Uniform(32))],
                    256,
                )
            } else {
                general.reserve(map.len().next_multiple_of(256));
                for &v in map {
                    let i = v as usize;
                    let start = offsets[i];
                    let len = offsets[i + 1] - start;
                    general.push([
                        v as f32,
                        (start >> 1) as f32,
                        len as f32,
                        (start & 1) as f32,
                    ]);
                }
                general.resize(map.len().next_multiple_of(256), [0.; 4]);
                (
                    &general,
                    "",
                    [("moved", B::Texture), ("fans", B::Texture)],
                    64,
                )
            };
            let points = atlas(ctx, 256, ids)?;
            // Specialize per packet. Dense maps keep the small shared array.
            let capacity = if tiled.is_none() {
                0
            } else if ids
                .iter()
                .step_by(256)
                .any(|v| ((v[1] as u32 >> 9) & 1023) > 288)
            {
                512
            } else {
                288
            };
            let surface = |linear: bool| {
                pipeline(
                    format!(
                        "#define TI_LINEAR {}\n#define TI_TILED {capacity}\n{bend}\n{}",
                        u32::from(linear),
                        include_str!("wind_surface.hlsl")
                    ),
                    "wind_surface",
                    &[
                        bindings[0],
                        bindings[1],
                        ("mapping", B::Texture),
                        (
                            "pose_out",
                            if linear {
                                B::ReadWriteBuffer
                            } else {
                                B::WriteTexture(F::Rgba32Float)
                            },
                        ),
                    ],
                    [256 / threads, map.len().div_ceil(256) as u32, 1],
                    threads,
                )
                .map_err(|e| invalid(&e.to_string()))
            };
            parts.push(Part {
                points,
                surface: surface(false)?,
                vertices: surface(true)?,
                count: map.len(),
            });
        }
        Ok(Self {
            limits: None,
            rest,
            intermediate,
            parts,
            envelope,
            count,
        })
    }
}

/// Evaluate every point once, then gather it into all render packets.
/// Keeps prior poses on the ordered render queue for motion vectors.
///
/// # Errors
/// Invalid wind, stream count, context, or GPU submission.
pub fn evaluate(jobs: &[Binding<'_>]) -> Result<NativeSubmission, NativeError> {
    let mut outputs = Vec::new();
    for job in jobs {
        let d = job.rig;
        let w = job.wind;
        if !w.cycles.is_finite()
            || !w.direction_degrees.is_finite()
            || [w.strength, w.flex, w.flutter]
                .iter()
                .any(|v| !(0.0..=3.0).contains(v))
            || job.outputs.len() != d.parts.len()
        {
            return Err(invalid("invalid wind controls or streams"));
        }
        let bounds = if let Some((bounds, maximum)) = d.limits {
            let active = lod::amplitudes(w);
            if active[0] > maximum[0] || active[1] > maximum[1] {
                return Err(invalid("wind exceeds the plant deformation envelope"));
            }
            bounds
        } else {
            d.envelope.bounds(w)
        }
        .map(|v| v.to_array());
        for (part, &stream) in d.parts.iter().zip(job.outputs) {
            if stream.vertex_count() != part.count {
                return Err(invalid("wind vertex count mismatch"));
            }
            outputs.push(GpuOutput { stream, bounds });
        }
    }
    evaluate_gpu_resident(&outputs, |batch, target| {
        let mut cursor = 0;
        for job in jobs {
            let d = job.rig;
            let w = job.wind;
            let (sin, cos) = w.direction_degrees.to_radians().sin_cos();
            let args = [
                cos,
                sin,
                w.cycles.fract() * std::f32::consts::TAU,
                w.strength * w.flex,
                w.flutter * w.strength,
                d.count as f32,
                0.,
                0.,
            ];
            let params = batch.buffer(bytemuck::bytes_of(&args).to_vec())?;
            let rest = batch.import_texture(&d.rest)?;
            let (first, second) = if let Some(stage) = &d.intermediate {
                let positions = batch.import_texture(&stage.positions)?;
                let fans = batch.import_texture(&stage.fans)?;
                batch.record(&stage.bend, &[rest, params, positions])?;
                (positions, fans)
            } else {
                (rest, params)
            };
            for part in &d.parts {
                let map = batch.import_texture(&part.points)?;
                let (kernel, output) = match target[cursor] {
                    GpuDestination::Atlas(dst) => (&part.surface, dst),
                    GpuDestination::Vertices(dst) => (&part.vertices, dst),
                };
                batch.record(kernel, &[first, second, map, output])?;
                cursor += 1;
            }
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tile_spanning_a_packet_seam_keeps_authored_fans_and_axis_references() {
        let mut points = vec![Point::default(); 4096];
        for i in [3, 3020, 3021, 3022] {
            points[i] = Point {
                position: [i as f32, 1., 2.],
                arm: [0., 1., 0.],
                axis: [1., 0., 0.],
                pendant: 0.25,
            };
        }
        let (offsets, pairs) =
            adjacency(points.len(), &[[3, 3020, 3021], [3, 3021, 3022]]).unwrap();
        let mut copies = Vec::new();
        let ids = tiled_map(&[3, 3022], &offsets, &pairs, &mut copies, 4).unwrap();
        assert_eq!(copies, [3, 3020, 3021, 3022]);
        assert_eq!(
            ids[0],
            [4096., ((2 << 19) | (4 << 9)) as f32, 0xba_a9u32 as f32, 0.]
        );
        assert_eq!(
            ids[1],
            [4096., ((1 << 19) | (4 << 9) | 3) as f32, 0x75u32 as f32, 0.]
        );
        assert_eq!(ids[255], [4096., (4 << 9) as f32, 0., 0.]);
        assert!(tiled_map(&[3, 3022], &offsets, &pairs, &mut Vec::new(), 3).is_none());
        let (data, _, width) = rest_data(&points, &copies).unwrap();
        assert_eq!(width, 2048);
        for (j, &point) in copies.iter().enumerate() {
            let src = point as usize / 1024 * 2048 + point as usize % 1024;
            for k in [0, 1024] {
                assert_eq!(data[src + k], data[4 * 2048 + j + k]);
            }
        }
        assert_eq!(data[5 * 2048], [1., 0., 0., 0.]);
    }

    #[test]
    fn packed_fan_and_tile_limits_preserve_the_complete_ring() {
        let encode = |faces: &[[u32; 3]], map: &[u32]| {
            let (offsets, pairs) = adjacency(513, faces).unwrap();
            tiled_map(map, &offsets, &pairs, &mut Vec::new(), 0)
        };
        let boundary = encode(&[[8, 0, 15]; 6], &[8]).unwrap();
        assert_eq!(boundary.len(), 256);
        assert_eq!(
            boundary[0],
            [
                0.,
                (8 | (16 << 9) | (6 << 19)) as f32,
                0xf0f0f0u32 as f32,
                0xf0f0f0u32 as f32
            ]
        );
        assert_eq!(boundary[255], [0., (16 << 9) as f32, 0., 0.]);
        assert!(encode(&[[8, 0, 15]; 7], &[8]).is_none());
        assert!(encode(&[[8, 0, 16]], &[8]).is_none());
        assert!(encode(&[[9, 0, 15]], &[9]).is_none());
        assert!(encode(&[[8, 0, 15], [281, 282, 287]], &[8, 281]).is_some());
        let sparse = encode(&[[8, 0, 15], [511, 510, 509]], &[8, 511]).unwrap();
        assert_eq!(sparse[1][1], (511 | (512 << 9) | (1 << 19)) as f32);
        assert_eq!(sparse[255][1], (512 << 9) as f32);
        assert!(encode(&[[8, 0, 15], [511, 510, 512]], &[8, 511]).is_none());
    }
}
