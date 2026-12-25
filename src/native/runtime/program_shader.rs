//! Common pipelines for complete application source and build-compiled filters.
//! Shader source is never generated or rewritten by this execution layer.
mod brush_invocation;
mod brushes;
#[cfg(any(feature = "dx12", feature = "vulkan"))]
pub(crate) mod dxc;
#[cfg(any(feature = "dx12", feature = "vulkan"))]
pub(super) mod jobs;
mod layout;
pub(crate) mod pipeline;
#[cfg(test)]
mod tests;
use super::Result;
#[cfg(any(feature = "dx12", feature = "vulkan"))]
use super::shader_cache as cache;
pub(crate) use brush_invocation::{Output, record as record_brush};
pub(crate) use brushes::{BrushImages, brushes_for_filter, prepare_brushes};
pub(crate) use pipeline::record as record_pipeline;
#[cfg(feature = "metal")]
pub(crate) fn config_layout() -> &'static [crate::native::shaders::UniformLayout] {
    layout::CONFIG
}
use std::rc::Rc;

/// Execution belongs to the internal kernel, never to a shader name or a
/// substring in application-supplied HLSL. Each kind has its own cache key.
#[cfg(any(feature = "dx12", feature = "vulkan"))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum KernelExecution {
    #[default]
    Compute,
    ShaderObject,
    RayGeneration,
    /// A DXR library with an optional SM 6.9 implementation and a 6.5 path.
    ReorderableRayGeneration,
}
#[cfg(any(feature = "dx12", feature = "vulkan"))]
impl KernelExecution {
    pub(crate) const fn is_ray_generation(self) -> bool {
        matches!(self, Self::RayGeneration | Self::ReorderableRayGeneration)
    }
}
#[derive(Debug)]
pub(crate) struct NativeSource {
    pub(crate) key: String,
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub(crate) execution: KernelExecution,
    pub(crate) entry: Rc<str>,
    pub(crate) bindings: Vec<crate::native::shaders::Binding>,
    pub(crate) workgroup: [u32; 3],
    #[cfg(feature = "metal")]
    pub(crate) config: bool,
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub(crate) interface_bindings: Rc<[crate::ShaderBinding]>,
    pub(super) metal: Option<Rc<str>>,
    pub(super) hlsl: Option<Rc<str>>,
}
impl NativeSource {
    pub(crate) fn text(&self, metal: bool) -> Result<&str> {
        if metal {
            self.metal.as_deref()
        } else {
            self.hlsl.as_deref()
        }
        .ok_or_else(|| {
            if metal {
                "shader has no Metal source"
            } else {
                "shader has no HLSL source"
            }
            .into()
        })
    }
}
