/// The internal kernel selects its execution kind and cache key independently
/// of shader names or text supplied by applications.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum KernelExecution {
    #[default]
    Compute,
    ShaderObject,
    RayGeneration,
    /// A DXR library with an optional SM 6.9 implementation and a 6.5 path.
    ReorderableRayGeneration,
}

impl KernelExecution {
    pub(crate) const fn is_ray_generation(self) -> bool {
        matches!(self, Self::RayGeneration | Self::ReorderableRayGeneration)
    }
}
