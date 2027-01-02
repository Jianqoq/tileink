//! Hardware queries share indexed meshes and placements with rasterization.
use super::{
    super::{graphics, invalid},
    SamplingDevice,
};
use crate::native::runtime::ray::Acceleration;
use crate::{NativeError, NativeShaderBatch, NativeShaderResource, ShaderPipeline};
use std::rc::Rc;
#[cfg(any(feature = "dx12", feature = "vulkan"))]
pub mod hybrid;
mod library;
pub(super) use library::Library;
mod environment;
mod light;
mod photometry;
pub use photometry::IesProfile;
pub(in crate::native::scene3d) mod light_distribution;
pub use environment::{Daylight, GpuEnvironment};
mod mesh_light;
pub use light::{GpuLights, Light, LightKind};
pub use mesh_light::MeshLight;
mod light_selection;
pub use light_selection::{LightClipmap, LightGrid, LightSelection};
mod light_batch;
pub use light_batch::{GpuLightBatch, LightRequest};
mod light_draw;
mod light_program;
pub use light_draw::{GpuLightSampler, LightDraw};
mod alpha_pack;
mod cache;
mod opacity;
// Managed transport filters the TLAS before visiting a BLAS. Public query
// snapshots retain the all-visible default for nonzero user masks.
pub(super) const CAMERA_MASK: u8 = 1;
pub(super) const SECONDARY_MASK: u8 = 8;
pub(super) const INTERIOR_MASK: u8 = 2;
pub(super) const DIRECT_MASK: u8 = 4;
#[derive(Clone, Copy, Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "Independent shader capabilities"
)]
pub(in crate::native::scene3d) struct Layout {
    pub meshes: u32,
    pub masks: u32,
    pub pages: u32,
    // Constant cutouts and vertex alpha have no texture descriptors.
    pub opacity: bool,
    pub nee_exclusions: bool,
    pub transport_masks: bool,
    pub clustered: bool,
    pub grouped: bool,
    pub organized: bool,
    pub software: bool,
}
impl Layout {
    fn append_inputs(self, inputs: &mut Vec<&'static str>, material: bool) {
        if self.software {
            inputs.extend(["soft_data", "soft_top", "objects"]);
        } else {
            inputs.extend(INPUTS);
        }
        if self.masks > 0 {
            inputs.push("opacity_maps");
        }
        if material {
            inputs.push("path_table");
            if self.pages > 0 {
                inputs.push("path_maps");
            }
        }
    }
    pub const fn supports(self, next: Self) -> bool {
        self.meshes >= next.meshes
            && self.masks == next.masks
            && self.pages == next.pages
            && self.opacity == next.opacity
            && self.nee_exclusions == next.nee_exclusions
            && self.transport_masks == next.transport_masks
            && self.clustered == next.clustered
            && self.grouped == next.grouped
            && self.organized == next.organized
            && self.software == next.software
    }
}
mod animate;
pub use animate::TransformStream;
#[cfg(any(feature = "dx12", feature = "vulkan"))]
mod group;
#[cfg(any(feature = "dx12", feature = "vulkan"))]
mod prepare;
mod slots;
pub use slots::Growth;
mod compile;
mod lod;
#[cfg(any(feature = "dx12", feature = "vulkan"))]
mod maintenance;
mod membership;
#[cfg(feature = "dx12")]
mod organization;
mod pose_groups;
#[cfg(any(feature = "dx12", feature = "vulkan"))]
mod redirect;
#[cfg(any(feature = "dx12", feature = "vulkan"))]
mod replace;
#[cfg(any(feature = "dx12", feature = "vulkan"))]
pub(in crate::native::scene3d) use redirect::PoseSlot;
mod top;
mod tracked;
pub use lod::RayLod;
pub use top::{AccelerationBytes, RayGeometry, TlasMode, TlasPolicy};
mod update;
pub use update::{BuildPolicy, SceneStats, Update};
mod material;
pub use material::MaterialOutput;
pub(in crate::native::scene3d) use material::PaletteChange;
mod origin;
pub use origin::SceneOrigin;
mod motion;
pub use crate::scene3d::passes::path::visibility_debug::DebugView;
#[cfg(any(feature = "dx12", feature = "vulkan"))]
mod raster;
pub(super) mod visibility;
pub use visibility::{GpuVisibility, PrimaryCamera};
pub(in crate::native::scene3d) use visibility::{PrimaryLayout, PrimarySource};
pub(in crate::native::scene3d) mod paths;
mod radiance;
mod reference;
mod transport;
mod transport_kernel;
mod tuning;
pub use radiance::RadianceCache;
pub use tuning::{NeeAtTuning, OrcaTuning, PathTuning, RouletteTuning, SharcTuning};
mod filter;
pub(in crate::native::scene3d) use filter::FilterPass;
pub use filter::{FilterCamera, GpuRayFilter, RayFilter, RayModel};
pub use transport::{
    GpuTransport, PathEntry, PathSampling, TransportMode, TransportSettings, TransportSignals,
};
mod allocation;
mod energy;
mod guiding;
pub(in crate::native::scene3d) use reference::ReferenceWindow;
pub use reference::{GpuReferenceTracer, ReferenceSettings};
mod queries;
pub use cache::{QueryCache, QueryFlags};
pub use paths::{GpuPathSampler, PathBudget, PathStop, Roulette};
pub use queries::GpuQueries;
type Result<T> = std::result::Result<T, NativeError>;
pub(super) const INPUTS: [&str; 3] = ["scene_as", "mesh_buffers", "objects"];
pub(super) const QUERY: &str = concat!(
    "\n// TI_SCENE_FUNCTIONS\n",
    "#ifdef TI_MASKS\n#define TI_ALPHA_PAGE(tex) opacity_maps[NonUniformResourceIndex(tex)]\n",
    include_str!("../../../shaders/sampling/scene/alpha.hlsli"),
    "\n#undef TI_ALPHA_PAGE\n#endif\n",
    include_str!("../../../shaders/sampling/scene/query.hlsli"),
    "\n",
    include_str!("../../../shaders/sampling/scene/launch_offset.hlsli"),
    "\n",
    include_str!("../../../shaders/hybrid/software.hlsli")
);
pub(in crate::native::scene3d) const EXACT: usize = 1 << 24;

// A frame and its emissive triangle table must use the very same placement
// order, mesh slots and opacity masks, whichever traversal is selected.
trait TraceScene {
    fn identity(&self) -> &Rc<()>;
    fn instances(&self) -> &[cache::InstanceKey];
    fn meshes(&self) -> &[crate::native::runtime::ray::MeshInput];
    fn descriptors(&self) -> Layout;
    fn bind(&self, b: &mut NativeShaderBatch) -> Result<Vec<NativeShaderResource>>;
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    fn opacity(&self) -> &opacity::Opacity;
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    fn has_gpu_transforms(&self) -> bool;
}
impl TraceScene for QueryView {
    fn identity(&self) -> &Rc<()> {
        &self.identity
    }
    fn instances(&self) -> &[cache::InstanceKey] {
        &self.keys
    }
    fn meshes(&self) -> &[crate::native::runtime::ray::MeshInput] {
        &self.inputs
    }
    fn descriptors(&self) -> Layout {
        self.descriptors()
    }
    fn bind(&self, b: &mut NativeShaderBatch) -> Result<Vec<NativeShaderResource>> {
        self.bind(b)
    }
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    fn opacity(&self) -> &opacity::Opacity {
        &self.opacity
    }
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    fn has_gpu_transforms(&self) -> bool {
        self.motion.is_some()
    }
}

// Fixed fetches require every bind vertex to have the basic layout.
// A compact pose also occupies 32 bytes but its normal starts at byte 16.
#[derive(Clone, Copy, PartialEq, Eq)]
enum VertexFetch {
    General,
    Rigid32,
    Mixed32,
}

/// Borrowed result of preparing a render scene. There is no independent
/// instance setter or geometry upload interface on a query view.
pub struct QueryView {
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    maintenance: maintenance::Maintenance,
    pub(super) map: Acceleration,
    geometry: RayGeometry,
    pub(super) identity: Rc<()>,
    // Identifies the last revision that wrote affine rows. A Weak keeps
    // the identity unique without retaining a scene or allocating per pose.
    transform_revision: std::rc::Weak<()>,
    geometry_parent: Option<std::rc::Weak<()>>,
    // Only set on a membership transition. A fresh pose revision always
    // addresses the immediately preceding layout without this map.
    streamed_rows: Option<Box<[u32]>>,
    pub(super) parent: Option<std::rc::Weak<()>>,
    opacity: opacity::Opacity,
    motion: Option<animate::Stream>,
    // Per-mesh dirty flags for poses with unchanged host placements.
    // Only camera-only reprojection needs these on the GPU.
    host_pose_changes: Vec<u32>,
    objects: crate::native::runtime::buffer::Buffer,
    pending: update::Pending,
    stats: SceneStats,
    allocation: (Growth, usize, TlasPolicy),
    refits: u32,
    turnover: usize,
    pub(super) revision: u32,
    inputs: Vec<crate::native::runtime::ray::MeshInput>,
    pages: Vec<Rc<super::super::Mesh>>,
    meshes: Vec<Rc<graphics::Geometry>>,
    keys: Vec<cache::InstanceKey>,
    extended: bool,
    vertex_fetch: VertexFetch,
    // Descriptor capacity only. Acceleration, revisions and storage use real counts.
    stream_slots: u32,
    // Masked instances whose UVs require an indexed vertex fetch.
    irregular_masks: usize,
    // Upper bound validated when binding instance IDs to material rows.
    material_count: usize,
    linear: bool,
    order: Vec<usize>,
    ids: std::collections::HashSet<u64>,
    references: Vec<usize>,
    /// Single-use static slots and their TLAS rows in a fixed pose scene.
    /// Consumed once the asynchronous compact-size report is available.
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    static_rows: Vec<(usize, usize)>,
    // Endpoint membership changes always recompile the proposal domain.
    endpoint_meshes: Vec<bool>,
    endpoints: u32,
}

fn geometry_slots(meshes: usize, reserved: u32) -> u32 {
    (3 * meshes as u32).next_power_of_two().max(reserved)
}

#[test]
fn streaming_geometry_reservation_is_a_floor_not_a_mesh_limit() {
    assert_eq!(geometry_slots(2, 0), 8);
    assert_eq!(geometry_slots(2, 1024), 1024);
    assert_eq!(geometry_slots(341, 1024), 1024);
    assert_eq!(geometry_slots(342, 1024), 2048);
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
    /// Triangles using hardware opacity micromaps. Instances sharing the
    /// same rigid mesh or the same mesh and pose count only once.
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    #[must_use]
    pub fn opacity_mapped_triangles(&self) -> u64 {
        self.inputs
            .iter()
            .filter(|input| input.cutout.is_some())
            .map(|input| u64::from(input.indices / 3))
            .sum()
    }
    /// Map a one-based hit from the query shader to its renderer instance ID.
    #[must_use]
    pub fn instance_id(&self, hit: u32) -> Option<u64> {
        let k = self.keys.get(hit.checked_sub(1)? as usize)?;
        Some(if let Some(i) = k.anchor {
            self.keys[i as usize].id
        } else {
            k.id
        })
    }
    fn transform_count(&self) -> usize {
        if self.keys.last().is_none_or(|k| k.anchor.is_none()) {
            self.keys.len()
        } else {
            self.keys.partition_point(|k| k.anchor.is_none())
        }
    }
    #[must_use]
    pub fn triangle_count(&self) -> u64 {
        // Membership already maintains this histogram for pose refits.
        self.inputs
            .iter()
            .zip(&self.references)
            .map(|(mesh, &copies)| u64::from(mesh.indices / 3) * copies as u64)
            .sum()
    }
    #[must_use]
    pub const fn mesh_count(&self) -> usize {
        self.meshes.len()
    }
    pub(in crate::native::scene3d) const fn has_coverage(&self) -> bool {
        !self.opacity.rows.is_empty()
    }
    pub(super) fn descriptors(&self) -> Layout {
        Layout {
            meshes: geometry_slots(self.map.meshes, self.stream_slots),
            masks: self.opacity.images.len() as u32,
            pages: 0,
            opacity: self.has_coverage(),
            nee_exclusions: !self.opacity.excluded.is_empty()
                && self.opacity.transport_masks.is_empty(),
            transport_masks: !self.opacity.transport_masks.is_empty(),
            clustered: self.geometry == RayGeometry::RtxMegaGeometry,
            grouped: self.map.groups.is_some(),
            organized: self.map.organized(),
            software: false,
        }
    }
    pub(super) fn bind(&self, b: &mut NativeShaderBatch) -> Result<Vec<NativeShaderResource>> {
        self.bind_masks(b, &self.opacity.images)
    }

    fn bind_masks(
        &self,
        b: &mut NativeShaderBatch,
        masks: &[crate::NativeTexture],
    ) -> Result<Vec<NativeShaderResource>> {
        if self.inputs.iter().any(|m| {
            m.pose
                .as_ref()
                .is_some_and(crate::native::runtime::ray::PoseInput::changed)
        }) {
            return Err(invalid("pose changed after query preparation"));
        }
        let map = NativeShaderResource(b.batch.acceleration(&self.map));
        let updates = match &self.pending {
            update::Pending::Rows(rows) if !self.map.built.get() => rows
                .iter()
                .map(|(offset, v)| (*offset, v.as_slice()))
                .collect(),
            _ => Vec::new(),
        };
        let table = b
            .batch
            .import_buffer(&self.objects, &updates)
            .map_err(NativeError::Recording)?;
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        if !self.map.built.get() {
            let input = self.prepare(b, NativeShaderResource(table))?;
            let vertices = self.prepare_cluster_vertices(b, map)?;
            self.maintenance.arm_timer(&self.map);
            b.batch.build_scene(map.0, input.map(|v| v.0), vertices);
        }
        let mut out = vec![map, map, NativeShaderResource(table)];
        if !masks.is_empty() {
            let imported = masks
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
enum QueryKind {
    Direct,
    Primary(PrimaryLayout),
    Moving,
}
/// Cache each program by descriptor capacity. Keeping motion and static
/// kernels separate avoids rebinding history on cuts or on static frames.
struct QueryKernel {
    kind: QueryKind,
    cached: Option<(Layout, bool, ShaderPipeline)>,
}
impl QueryKernel {
    const fn new(kind: QueryKind) -> Self {
        Self { kind, cached: None }
    }

    fn get(&mut self, scene: &QueryView, size: [u32; 2]) -> Result<&ShaderPipeline> {
        self.program(scene, size, false)
    }

    fn program(
        &mut self,
        scene: &QueryView,
        size: [u32; 2],
        raster: bool,
    ) -> Result<&ShaderPipeline> {
        self.with_layout(scene.descriptors(), size, raster)
    }
    fn with_layout(&mut self, n: Layout, size: [u32; 2], raster: bool) -> Result<&ShaderPipeline> {
        if self
            .cached
            .as_ref()
            .is_none_or(|(l, prev, _)| *prev != raster || !l.supports(n))
        {
            let (input, extra, body) =
                if matches!(self.kind, QueryKind::Primary(_) | QueryKind::Moving) {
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
            let moving = matches!(self.kind, QueryKind::Moving);
            let motion = if moving {
                include_str!("../../../shaders/sampling/scene/motion.hlsli")
            } else {
                ""
            };
            let layout = if matches!(self.kind, QueryKind::Primary(PrimaryLayout::Surface)) {
                "#define TI_SURFACE_HITS 1\n"
            } else {
                ""
            };
            let resolve = if raster {
                include_str!("../../../shaders/sampling/scene/raster.hlsli")
            } else {
                ""
            };
            let header =
                super::resident::prelude(&format!("{layout}{QUERY}\n{motion}\n{resolve}\n{extra}"));
            let mut inputs = vec![input];
            n.append_inputs(&mut inputs, false);
            if raster {
                inputs.push("raster_ids");
            }
            if moving {
                inputs.push("prior_pose");
            }
            let program = super::program::indexed_kernel(size, &inputs, &header, "", body, n)?;
            self.cached = Some((n, raster, program));
        }
        self.cached
            .as_ref()
            .map(|v| &v.2)
            .ok_or_else(|| invalid("missing query program"))
    }
}
