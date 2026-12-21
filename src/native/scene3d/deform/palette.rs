//! Compute a whole batch of mesh-local joint matrices before any of its
//! vertices are consumed. A joint is one invocation, independent of vertex count.
//! Bevy still owns bone hierarchy propagation and the animation clock.
use super::*;
use std::time::Instant;

pub struct Binding<'a> {
    pub deformer: &'a Deformer,
    pub pose: &'a Pose,
    pub output: &'a Stream,
}
fn pipeline(groups: u32) -> Result<ShaderPipeline, crate::ShaderError> {
    let common = include_str!("../../../shaders/palette.hlsli");
    let kernel = ShaderKernel::new(
        ShaderSources {
            hlsl: Some(
                include_str!("../../../shaders/palette.hlsl").replace("/* COMPOSE */", common),
            ),
            metal: Some(
                include_str!("../../../shaders/palette.metal").replace("/* COMPOSE */", common),
            ),
        },
        "compose_joints",
        [64, 1, 1],
        vec![
            ShaderBinding {
                slot: 0,
                name: "bones".into(),
                kind: B::ReadBuffer,
            },
            ShaderBinding {
                slot: 1,
                name: "palette".into(),
                kind: B::ReadWriteBuffer,
            },
        ],
    )?;
    ShaderPipeline::new(
        (0..2)
            .map(|index| ShaderResource::External {
                index,
                kind: R::Buffer,
            })
            .collect(),
        vec![ShaderPass {
            kernel,
            bindings: vec![(0, 0), (1, 1)],
            dispatch: ShaderDispatch::Groups([groups, 1, 1]),
        }],
    )
}
// Four pose indices per row, one inverse mesh matrix per pose, then
// world and inverse-bind matrix pairs in joint order. See palette.hlsli.
fn joint_data(poses: &[&Pose], count: usize, bytes: usize) -> Vec<u8> {
    let mut data = Vec::with_capacity(bytes);
    data.extend_from_slice(bytemuck::bytes_of(&[
        count as f32,
        poses.len() as f32,
        0.,
        0.,
    ]));
    for (index, p) in poses.iter().enumerate() {
        let id = (index as f32).to_ne_bytes();
        for _ in &p.joints {
            data.extend_from_slice(&id);
        }
    }
    data.resize(16 + count.div_ceil(4) * 16, 0);
    for p in poses {
        data.extend_from_slice(bytemuck::bytes_of(&p.inverse_mesh.to_cols_array()));
    }
    for p in poses {
        for (i, world) in p.joints.iter().enumerate() {
            let bind = p.inverse_bind.get(i).unwrap_or(&Mat4::IDENTITY);
            data.extend_from_slice(bytemuck::bytes_of(&[
                world.to_cols_array(),
                bind.to_cols_array(),
            ]));
        }
    }
    data
}

/// Validate all destinations and inputs before publishing any outputs.
///
/// Bind the same pose reference to multiple primitives to share the palette.
/// Motion history may still be reading an earlier stream on the same queue.
/// # Errors
/// Rejects empty, cross-device and duplicate batches, or excessive palettes.
pub fn evaluate_batch(jobs: &[Binding<'_>]) -> Result<NativeSubmission, NativeError> {
    let start = Instant::now();
    let ctx = &jobs
        .first()
        .ok_or_else(|| invalid("empty pose batch"))?
        .deformer
        .atlas
        .context;
    let mut ids = std::collections::HashSet::with_capacity(jobs.len());
    // Multiple mesh primitives may refer to one immutable pose. Keep the
    // joint offsets by reference, never by comparing floating-point matrices.
    let mut offsets = rustc_hash::FxHashMap::default();
    let mut poses = Vec::new();
    let mut count = 0usize;
    for job in jobs {
        let Binding {
            deformer: d,
            pose: p,
            output: s,
        } = job;
        if !ctx.shares_device(&d.atlas.context)
            || !ctx.shares_device(&s.context)
            || s.count != d.count
            || s.storage.size[0] != super::FULL_WIDTH
            || !ids.insert(std::ptr::from_ref(*s))
            || p.joints.len() > 65536
            || (!p.joints.is_empty() && p.joints.len() < d.required)
            || (!p.inverse_bind.is_empty() && p.inverse_bind.len() != p.joints.len())
            || (!p.weights.is_empty() && p.weights.len() != d.targets)
        {
            return Err(invalid("invalid skin, morph weights or deformation output"));
        }
        if let std::collections::hash_map::Entry::Vacant(slot) =
            offsets.entry(std::ptr::from_ref(*p))
        {
            if p.weights.iter().any(|v| !v.is_finite())
                || !p.inverse_mesh.is_finite()
                || p.joints
                    .iter()
                    .chain(&p.inverse_bind)
                    .any(|m| !m.is_finite())
            {
                return Err(invalid("invalid skin, morph weights or deformation output"));
            }
            slot.insert(count);
            if !p.joints.is_empty() {
                poses.push(*p);
            }
            count = count.saturating_add(p.joints.len());
        }
    }
    let limits = ctx.adapter.limits();
    // The shader stores offsets as exactly representable f32 integers.
    if count > (1 << 24) || count.div_ceil(64) > limits.dispatch_dimension as usize {
        return Err(invalid("joint batch exceeds device capacity"));
    }
    let bytes = 16 + count.div_ceil(4) * 16 + poses.len() * 64 + count * 128;
    if bytes > limits.storage_buffer_bytes as usize {
        return Err(invalid("joint batch exceeds device capacity"));
    }
    let mut batch = NativeShaderBatch::new(ctx);
    let palette = if count == 0 {
        batch.buffer(vec![0; 16])?
    } else {
        let raw = batch.buffer(joint_data(&poses, count, bytes))?;
        let out = NativeShaderResource(
            batch
                .batch
                .scratch(64 * count)
                .map_err(NativeError::Recording)?,
        );
        let graph = pipeline(count.div_ceil(64) as u32).map_err(|e| invalid(&e.to_string()))?;
        batch.record(&graph, &[raw, out])?;
        out
    };
    let mut writes = Vec::with_capacity(jobs.len());
    for job in jobs {
        let d = job.deformer;
        let pose = job.pose;
        // Immutable parameters share one aligned uniform upload per batch.
        let mut data = Vec::with_capacity(16 * super::pose_rows(d.targets));
        data.extend_from_slice(bytemuck::bytes_of(&[
            d.count as f32,
            pose.joints.len() as f32,
            pose.weights.len() as f32,
            offsets[&std::ptr::from_ref(pose)] as f32,
        ]));
        data.extend_from_slice(bytemuck::cast_slice(&pose.weights));
        data.resize(16 * super::pose_rows(d.targets), 0);
        let params = batch.buffer(data)?;
        let atlas = batch.import_texture(&d.atlas)?;
        let (target, buffer) = job.output.gpu_target(&mut batch, true)?;
        let (kernel, out) = match target {
            super::GpuDestination::Atlas(dst) => (&d.pipeline, dst),
            super::GpuDestination::Vertices(dst) => {
                let pipeline = d
                    .vertices
                    .get_or_init(|| super::pipeline(d.count.div_ceil(256) as u32, d.targets, true))
                    .as_ref()
                    .map_err(|e| invalid(&e.to_string()))?;
                (pipeline, dst)
            }
        };
        batch.record(kernel, &[atlas, params, out, palette])?;
        writes.push(buffer);
    }
    let receipt = batch.submit()?;
    for (job, target) in jobs.iter().zip(writes) {
        job.output.storage.publish(target);
        job.output
            .bounds
            .set(Some(job.deformer.envelope.posed(job.pose)));
    }
    Ok(receipt.measured("Skin and morph", start, 0))
}
