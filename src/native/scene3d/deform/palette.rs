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
/// Validate all destinations and inputs before publishing any outputs.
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
    let mut count = 0usize;
    for job in jobs {
        let Binding {
            deformer: d,
            pose: p,
            output: s,
        } = job;
        if !ctx.shares_device(&d.atlas.context)
            || !ctx.shares_device(&s.image.context)
            || s.count != d.count
            || s.image.size[0] != super::FULL_WIDTH
            || !ids.insert(std::ptr::from_ref(*s))
            || p.joints.len() > 65536
            || (!p.joints.is_empty() && p.joints.len() < d.required)
            || (!p.inverse_bind.is_empty() && p.inverse_bind.len() != p.joints.len())
            || (!p.weights.is_empty() && p.weights.len() != d.targets)
            || p.weights.iter().any(|v| !v.is_finite())
            || !p.inverse_mesh.is_finite()
            || p.joints
                .iter()
                .chain(&p.inverse_bind)
                .any(|m| !m.is_finite())
        {
            return Err(invalid("invalid skin, morph weights or deformation output"));
        }
        count = count.saturating_add(p.joints.len());
    }
    let limits = ctx.adapter.limits();
    if count.div_ceil(64) > limits.dispatch_dimension as usize
        || count > (limits.storage_buffer_bytes as usize - 16) / (12 * 16)
    {
        return Err(invalid("joint batch exceeds device capacity"));
    }
    let mut batch = NativeShaderBatch::new(ctx);
    let palette = if count == 0 {
        batch.buffer(vec![0; 16])?
    } else {
        let mut data = Vec::with_capacity(1 + count * 12);
        data.push([count as f32, 0., 0., 0.]);
        for job in jobs {
            let p = job.pose;
            for (i, world) in p.joints.iter().enumerate() {
                data.extend(p.inverse_mesh.to_cols_array_2d());
                data.extend(world.to_cols_array_2d());
                data.extend(
                    p.inverse_bind
                        .get(i)
                        .unwrap_or(&Mat4::IDENTITY)
                        .to_cols_array_2d(),
                );
            }
        }
        let raw = batch.buffer(bytemuck::cast_slice(&data).to_vec())?;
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
    let mut offset = 0;
    for job in jobs {
        let d = job.deformer;
        let pose = job.pose;
        let mut data = vec![[
            d.count as f32,
            pose.joints.len() as f32,
            pose.weights.len() as f32,
            offset as f32,
        ]];
        data.extend(pose.weights.iter().map(|&w| [w, 0., 0., 0.]));
        let params = batch.buffer(bytemuck::cast_slice(&data).to_vec())?;
        let atlas = batch.import_texture(&d.atlas)?;
        let out = batch.overwrite_texture(&job.output.image)?;
        batch.record(&d.pipeline, &[atlas, params, out, palette])?;
        offset += pose.joints.len();
    }
    let receipt = batch.submit()?;
    for job in jobs {
        job.output
            .bounds
            .set(Some(job.deformer.envelope.posed(job.pose)));
    }
    Ok(receipt.measured("Skin and morph", start, 0))
}
