use super::Renderer3D;
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[repr(u32)]
pub enum DebugView {
    #[default]
    Color,
    Albedo,
    Normals,
    Roughness,
    Metallic,
    Depth,

    /// Stable pseudocolor of the winning resident triangle cluster.
    Meshlets = 7,
    /// Distance in refinement levels from the finest streamed geometry.
    GeometryLod,
    /// Pinned coarse pages versus replaceable streamed pages.
    Residency,
    /// Rasterized triangle samples before the streamed depth test.
    Overdraw,
    /// Relative material work estimate, not a GPU clock counter.
    MaterialCost,
}
impl DebugView {
    #[must_use]
    pub const fn geometry(self) -> bool {
        matches!(
            self,
            Self::Meshlets | Self::GeometryLod | Self::Residency | Self::Overdraw
        )
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[repr(u8)]
pub enum AddressMode {
    #[default]
    Clamp,
    Repeat,
    Mirror,
}
impl Renderer3D {
    /// Inspect a G-buffer channel before tone mapping without recompiling the plan.
    pub fn set_debug_view(&mut self, view: DebugView) {
        if self.debug != view {
            self.reset_history();
        }
        self.debug = view;
    }
}
