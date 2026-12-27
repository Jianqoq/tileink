//! Native API adapters execute shared Canvas/retained compute batches.
pub(super) mod adapter;
#[cfg(any(feature = "dx12", feature = "vulkan"))]
pub mod allocations;
pub(super) mod pose;
#[cfg(any(feature = "dx12", feature = "vulkan"))]
pub(crate) mod profile;
pub(super) mod ray;
#[cfg(any(feature = "dx12", feature = "vulkan"))]
pub(super) mod residency;
#[cfg(any(feature = "dx12", feature = "vulkan"))]
pub(crate) mod warmup;
#[cfg(feature = "dx12")]
pub(crate) use dx12::timing::Timer;
#[cfg(feature = "vulkan")]
pub(crate) use vulkan::timing::Timer;
#[cfg(feature = "dx12")]
mod dx12;
#[cfg(feature = "dx12")]
pub(in crate::native) use dx12::ray::nvapi;
#[cfg(feature = "metal")]
pub(crate) use metal::graphics::Timer;
#[cfg(any(feature = "dx12", feature = "vulkan"))]
mod cache_directory;
pub(super) mod graphics;
#[cfg(all(test, any(feature = "dx12", feature = "vulkan")))]
#[path = "runtime/tests/isolation.rs"]
mod isolation;
#[cfg(all(test, not(feature = "metal")))]
mod lifecycle_gpu_tests;
#[cfg(feature = "metal")]
mod metal;
#[cfg(all(test, feature = "metal"))]
mod metal_lifecycle_gpu_tests;
#[cfg(any(feature = "dx12", feature = "vulkan"))]
mod pipeline_cache;
#[cfg(test)]
#[path = "runtime/tests/cases.rs"]
mod probe_cases;
mod program;
pub(crate) mod program_shader;
#[cfg(any(feature = "dx12", feature = "vulkan"))]
#[path = "../../build/native/cache.rs"]
mod shader_cache;
mod submissions;
pub(super) mod texture;
#[cfg(feature = "vulkan")]
pub(super) mod vulkan;
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[cfg(feature = "dx12")]
pub(super) unsafe fn enable_dx12_validation() -> Result<()> {
    // SAFETY: The caller guarantees pre-device debug setup; the creation gate serializes the forwarded DX12 call.
    unsafe { dx12::enable_validation() }
}

#[path = "runtime/compute.rs"]
pub(super) mod compute;
pub(super) mod reconstruction;
pub(super) mod renderer;

pub(super) mod buffer;

#[cfg(all(test, tileink_native_runtime))]
#[path = "runtime/tests/mesh_gpu.rs"]
mod mesh_gpu;

#[cfg(all(test, tileink_native_runtime))]
#[path = "runtime/tests/sweep_gpu.rs"]
mod sweep_gpu;

#[cfg(all(test, tileink_native_runtime))]
#[path = "runtime/tests/sdf_gpu.rs"]
mod sdf_gpu;

#[cfg(all(test, tileink_native_runtime))]
#[path = "runtime/tests/gpu_support.rs"]
pub(super) mod gpu_support;

#[cfg(all(test, tileink_native_runtime))]
#[path = "runtime/tests/shader_gpu.rs"]
mod shader_gpu;
#[cfg(all(test, tileink_native_runtime))]
#[path = "runtime/tests/shader_pipeline_gpu.rs"]
mod shader_pipeline_gpu;

#[cfg(test)]
#[path = "runtime/tests/batches.rs"]
mod batch_gpu_tests;
