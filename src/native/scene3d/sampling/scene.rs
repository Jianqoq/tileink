//! Hardware queries share indexed meshes and placements with rasterization.
use super::{
    super::{graphics, invalid},
    SamplingDevice,
};
use crate::native::runtime::ray::Acceleration;
use crate::{NativeError, NativeShaderBatch, NativeShaderResource, ShaderPipeline};
use std::rc::Rc;
mod library;
pub(super) use library::Library;
mod cache;
mod opacity;
#[derive(Clone, Copy, Default)]
pub(super) struct Layout {
    pub meshes: u32,
    pub masks: u32,
}
impl Layout {
    pub const fn supports(self, next: Self) -> bool {
        self.meshes >= next.meshes && self.masks == next.masks
    }
}
mod animate;
pub(in crate::native) mod schedule;
pub use schedule::MotionStats;
#[cfg(any(feature = "dx12", feature = "vulkan"))]
mod group;
#[cfg(any(feature = "dx12", feature = "vulkan"))]
mod prepare;
mod slots;
pub use slots::Growth;
mod compile;
mod lod;
mod membership;
mod top;
mod tracked;
pub use lod::RayLod;
pub use top::{AccelerationBytes, TlasMode, TlasPolicy};
mod update;
pub use update::{BuildPolicy, SceneStats, Update};
mod diagnostic;
mod material;
pub use material::MaterialOutput;
mod detail;
mod origin;
pub use origin::SceneOrigin;
mod feedback;
pub use feedback::FeedbackRate;
mod motion;
mod surface;
pub use diagnostic::DebugView;
pub(super) mod visibility;
pub use visibility::{GpuVisibility, PrimaryCamera};
mod queries;
mod view;
mod wave;
pub use cache::{QueryCache, QueryFlags};
pub use queries::GpuQueries;
pub use view::{CameraFrame, GpuSceneSampler};
type Result<T> = std::result::Result<T, NativeError>;
pub(super) const INPUTS: [&str; 3] = ["scene_as", "mesh_buffers", "objects"];
pub(super) const QUERY: &str = concat!(
    "\n// TI_SCENE_FUNCTIONS\n",
    include_str!("../../../shaders/sampling/scene/query.hlsli")
);
const EXACT: usize = 1 << 24;
/// Borrowed result of preparing a render scene. There is no independent
/// instance setter or geometry upload interface on a query view.
pub struct QueryView {
    pub(super) map: Acceleration,
    pub(super) identity: Rc<()>,
    geometry_parent: Option<std::rc::Weak<()>>,
    pub(super) parent: Option<std::rc::Weak<()>>,
    opacity: opacity::Opacity,
    motion: Option<animate::Stream>,
    objects: crate::native::runtime::buffer::Buffer,
    patches: Vec<(usize, Vec<u8>)>,
    stats: SceneStats,
    allocation: (Growth, usize, TlasPolicy),
    refits: u32,
    turnover: usize,
    pub(super) revision: u32,
    inputs: Vec<crate::native::runtime::ray::MeshInput>,
    pages: Vec<Rc<super::super::Mesh>>,
    meshes: Vec<Rc<graphics::Geometry>>,
    keys: Vec<cache::InstanceKey>,
    linear: bool,
    order: Vec<usize>,
    ids: std::collections::HashSet<u64>,
    references: Vec<usize>,
    endpoints: u32,
}

impl QueryView {
    fn slot(&self, ordinal: usize) -> Option<usize> {
        if self.linear {
            Some(ordinal)
        } else {
            self.order.get(ordinal).copied()
        }
    }
    /// Descriptor count of the current TLAS, including masked reserve slots.
    #[must_use]
    pub const fn capacity(&self) -> usize {
        self.map.count
    }
    /// Work required by the latest preparation. GPU work executes on first use.
    #[must_use]
    pub const fn stats(&self) -> SceneStats {
        self.stats
    }
    /// Map a one-based hit from the query shader to its renderer instance ID.
    #[must_use]
    pub fn instance_id(&self, hit: u32) -> Option<u64> {
        self.keys.get(hit.checked_sub(1)? as usize).map(|k| k.id)
    }
    #[must_use]
    pub fn triangle_count(&self) -> u64 {
        self.keys
            .iter()
            .map(|k| u64::from(self.inputs[k.slot].indices / 3))
            .sum()
    }
    #[must_use]
    pub const fn mesh_count(&self) -> usize {
        self.meshes.len()
    }
    pub(super) const fn descriptors(&self) -> Layout {
        Layout {
            meshes: (3 * self.map.meshes as u32).next_power_of_two(),
            masks: self.opacity.images.len() as u32,
        }
    }
    pub(super) fn bind(&self, b: &mut NativeShaderBatch) -> Result<Vec<NativeShaderResource>> {
        if self.inputs.iter().any(|m| {
            m.pose
                .as_ref()
                .is_some_and(crate::native::runtime::ray::PoseInput::changed)
        }) {
            return Err(invalid("pose changed after query preparation"));
        }
        let map = NativeShaderResource(b.batch.acceleration(&self.map));
        let updates = if self.map.built.get() {
            vec![]
        } else {
            self.patches
                .iter()
                .map(|(offset, v)| (*offset, v.as_slice()))
                .collect()
        };
        let table = b
            .batch
            .import_buffer(&self.objects, &updates)
            .map_err(NativeError::Recording)?;
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        if !self.map.built.get() {
            let input = self.prepare(b, NativeShaderResource(table))?;
            b.batch.build_scene(map.0, input.map(|v| v.0));
        }
        let mut out = vec![map, map, NativeShaderResource(table)];
        if !self.opacity.images.is_empty() {
            let imported = self
                .opacity
                .images
                .iter()
                .map(|t| b.import_texture(t))
                .collect::<Result<Vec<_>>>()?;
            out.push(b.texture_table(&imported)?);
        }
        Ok(out)
    }
}

impl SamplingDevice {
    /// The logical device must enable inline triangle queries.
    #[must_use]
    pub fn supports_ray_queries(&self) -> bool {
        self.context.adapter.ray_queries()
    }
}
/// Cache shader layouts by descriptor capacity, not instance count. The table
/// occupies the last SRV register range so unrelated bindings never move.
#[derive(Default)]
struct QueryKernel(Option<(Layout, ShaderPipeline)>);
impl QueryKernel {
    fn get(&mut self, scene: &QueryView, size: [u32; 2], primary: bool) -> Result<&ShaderPipeline> {
        self.compile(scene, size, primary, false)
    }
    fn compile(
        &mut self,
        scene: &QueryView,
        size: [u32; 2],
        primary: bool,
        queued: bool,
    ) -> Result<&ShaderPipeline> {
        if self
            .0
            .as_ref()
            .is_none_or(|(n, _)| !n.supports(scene.descriptors()))
        {
            let n = scene.descriptors();
            let (input, extra, body) = if primary {
                (
                    "raw_data",
                    include_str!("../../../shaders/sampling/scene/primary.hlsli"),
                    "if(all(p<settings.region.xy))ti_primary(p);}",
                )
            } else {
                (
                    "rays",
                    "",
                    include_str!("../../../shaders/sampling/scene/closest.hlsli"),
                )
            };
            let header = super::resident::prelude(&format!("{QUERY}\n{extra}"));
            let mut inputs = vec![input];
            let queued_body;
            let body = if queued {
                inputs.push("worklist");
                queued_body = format!(
                    "{}\n{body}",
                    include_str!("../../../shaders/sampling/scene/dequeue.hlsli")
                );
                &queued_body
            } else {
                body
            };
            inputs.extend(INPUTS);
            if n.masks > 0 {
                inputs.push("opacity_maps");
            }
            let program =
                super::restir::program::indexed_kernel(size, &inputs, &header, "", body, n)?;
            self.0 = Some((n, program));
        }
        self.0
            .as_ref()
            .map(|v| &v.1)
            .ok_or_else(|| invalid("missing query program"))
    }
}
