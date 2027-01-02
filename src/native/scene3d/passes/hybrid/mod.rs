//! Hybrid passes operating on renderer-selected inputs and native batches.
//! The viewport owns histories and storage between frames.

pub(in crate::native::scene3d) mod ambient;
pub(in crate::native::scene3d) mod base;
pub(in crate::native::scene3d) mod bindings;
pub(in crate::native::scene3d) mod compose;
pub(in crate::native::scene3d) mod denoise;
pub(in crate::native::scene3d) mod direct;
pub(in crate::native::scene3d) mod geometry;
pub(in crate::native::scene3d) mod graph;
pub(in crate::native::scene3d) mod light_proposals;
pub(in crate::native::scene3d) mod nrc;
pub(in crate::native::scene3d) mod optics;
pub(in crate::native::scene3d) mod orca;
pub(in crate::native::scene3d) mod queue;
pub(in crate::native::scene3d) mod reconstruction;
pub(in crate::native::scene3d) mod restir_gi;
pub(in crate::native::scene3d) mod sharc;

use crate::NativeShaderResource as Res;
use crate::scene3d::passes::{Result, invalid};

/// Convert an optional logical attachment to a required pass input.
pub(in crate::native::scene3d) fn required(resource: Option<Res>) -> Result<Res> {
    resource.ok_or_else(|| invalid("unproduced hybrid graph resource"))
}
