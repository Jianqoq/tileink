//! Reusable native 3D passes. Frame graphs select work and bind the required
//! resources. Passes record with the caller's native device and submission.
//!
//! Logical graph scheduling remains in [`super::render_graph`]. The separation
//! between declaring a pass and executing it is informed by Falcor 9.0, with
//! Tileink's existing resource, history and submission contracts.

pub(in crate::native::scene3d) mod buffers;
pub mod display;
mod meter;
pub use meter::{EyeAdaptation, RayMetering};
#[cfg(any(feature = "dx12", feature = "vulkan"))]
pub(in crate::native::scene3d) mod hybrid;
pub mod path;

use super::invalid;
use crate::{NativeError, NativeShaderBatch, NativeShaderResource, ShaderPipeline};

type Result<T> = std::result::Result<T, NativeError>;

/// Record one shader dispatch. Algorithms that need multiple dispatches
/// compose these operations in their execution order.
pub(in crate::native::scene3d) fn dispatch(
    batch: &mut NativeShaderBatch,
    shader: &ShaderPipeline,
    inputs: &[NativeShaderResource],
) -> Result<()> {
    if shader.passes().len() != 1 {
        return Err(invalid("a 3D pass requires one shader dispatch"));
    }
    batch.record(shader, inputs)
}
