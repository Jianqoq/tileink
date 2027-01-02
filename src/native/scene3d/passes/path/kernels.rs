//! Atomic sample, cache seed and adaptive-tail dispatches for path integration.
use crate::scene3d::passes::{Result, dispatch};
use crate::{NativeError, NativeShaderBatch, NativeShaderResource as Res, ShaderPipeline};

pub(in crate::native::scene3d) fn seed(
    batch: &mut NativeShaderBatch,
    shader: &ShaderPipeline,
    inputs: &[Res],
    guide_slots: Option<[usize; 2]>,
    optics: Option<[Res; 2]>,
    surface_motion: bool,
) -> Result<()> {
    let Some([signal, pose]) = guide_slots else {
        return dispatch(batch, shader, inputs);
    };
    // Seed tracing never writes camera reconstruction guides.
    let mut update = Vec::with_capacity(inputs.len());
    update.extend_from_slice(&inputs[..signal]);
    if let Some([previous_pose, _]) = optics {
        if surface_motion {
            update.push(previous_pose);
        }
        update.extend_from_slice(&inputs[pose + 2..]);
    } else {
        update.extend_from_slice(&inputs[pose..]);
    }
    dispatch(batch, shader, &update)
}

pub(in crate::native::scene3d) fn sample(
    batch: &mut NativeShaderBatch,
    shader: &ShaderPipeline,
    inputs: &mut [Res],
    uniform: Option<&[u8]>,
) -> Result<()> {
    // Keep the film address in the original global pixel domain when a
    // Local pass is reused for the next band.
    if let Some(uniform) = uniform {
        inputs[0] = batch.buffer(uniform.to_vec())?;
    }
    dispatch(batch, shader, inputs)
}

pub(in crate::native::scene3d) fn select_tail(
    batch: &mut NativeShaderBatch,
    shader: &ShaderPipeline,
    inputs: &mut [Res],
    config: &mut [[u32; 4]; 8],
) -> Result<()> {
    config[3][2..].fill(0);
    config[5][0] |= 1 << 31;
    sample(batch, shader, inputs, Some(bytemuck::bytes_of(config)))
}

pub(in crate::native::scene3d) fn launch_tail(
    batch: &mut NativeShaderBatch,
    launch: Res,
) -> Result<()> {
    batch
        .batch
        .indirect(launch.0, 0)
        .map_err(NativeError::Recording)
}
