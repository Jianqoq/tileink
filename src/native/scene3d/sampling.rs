//! Addressed Monte Carlo samples. No camera, scene or renderer is needed.
//!
//! Keep the capacity fixed while varying the actual count. Each frame owns
//! a disjoint block of addresses so skipping a lobe cannot shift later draws.

mod allocator;
mod config;
pub mod diagnostics;
pub(in crate::native::scene3d) mod gpu;
#[cfg(any(feature = "dx12", feature = "vulkan"))]
pub(super) use gpu::program as compute_program;
pub mod resident;
mod resources;
pub mod scene;
mod sequence;
pub use allocator::{GpuBudget, Motion};
pub mod budget;
pub mod distribution;
pub mod importance;
pub(in crate::native::scene3d) mod program;
pub mod reuse;
pub use budget::{Adaptive, Allocation, SamplingPlan};
pub use gpu::{Probe, SampleGrid};
pub use resources::SamplingDevice;

/// Optional shader fragments for native consumers. Append just the needed
/// functions after the sequence library. These do not declare bindings.
pub mod shader;
pub use config::*;
