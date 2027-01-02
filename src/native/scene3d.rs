//! Indexed forward rendering with a persistent depth attachment. Host/ECS
//! data is borrowed each frame. Immutable mesh buffers outlive individual views.
use super::{
    NativeContext, NativeError, NativeSubmission, NativeTexture,
    runtime::{compute::ComputeBatch, graphics},
};
pub use glam::{Mat4, Vec3};
use std::rc::Rc;

mod aa;
mod mesh_layout;
use mesh_layout::{CutoutSupport, MeshLayout};
#[cfg(any(feature = "dx12", feature = "vulkan"))]
pub(super) mod mega;
#[cfg(feature = "dx12")]
mod sealed_box;
#[cfg(any(feature = "dx12", feature = "vulkan"))]
pub use mega::{MegaGeometrySettings, MegaGeometryUsage};
#[cfg(any(feature = "dx12", feature = "vulkan"))]
mod ray_clusters;
#[derive(Clone, Copy)]
enum ClusterSource<'a> {
    Original,
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    Spatial,
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    Continuous,
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    SharedPage {
        labels: Option<&'a [u32]>,
        bind: Option<&'a graphics::Geometry>,
        streams: Option<&'a [graphics::GeometryPool; 2]>,
    },
    Labels(&'a [u32]),
}
pub mod adaptive_quality;
pub mod curves;
pub mod passes;
pub mod render_graph;
mod resolution;
pub mod sampling;
#[cfg(any(feature = "dx12", feature = "vulkan"))]
pub use sampling::scene::hybrid;
#[cfg(any(feature = "dx12", feature = "vulkan"))]
pub mod streaming;
mod supersample;
pub use resolution::SuperResolution;
pub use supersample::Supersampling;
pub mod deform;
mod display;
#[cfg(test)]
pub(crate) mod lifetime_tests;
pub mod particles;
pub mod pbr;
mod spray;
pub use aa::Msaa;
pub use display::{AddressMode, DebugView};
mod scene;
mod visibility;
pub use scene::{RenderSettings, Scene3D, SceneFrame, SceneInstance, SceneStats, attachment_bytes};
pub use visibility::{LodChain, LodErrorAxis};

/// Object-space position and normal. UVs use a top-left origin and clamp to `[0, 1]`.
#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Vertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
}

enum Geometry {
    Fixed(Rc<graphics::Geometry>),
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    Streamed(Rc<pbr::virtual_geometry::streamed::Stream>),
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    Continuous(Rc<pbr::virtual_geometry::shared::Source>),
}

/// Immutable geometry shared by instances. Streamed meshes only pin coarse pages.
pub struct Mesh {
    // Only opted-in uploads and adapters without native ray queries retain
    // these bytes. Hardware rendering does not keep a second copy.
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    software: Option<Rc<hybrid::Source>>,
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    emitter_bounds: Option<Rc<[[Vec3; 2]]>>,
    #[cfg(feature = "dx12")]
    closed_box_faces: Option<[u16; 6]>,
    #[cfg(feature = "dx12")]
    ray_cuts: Option<Rc<[crate::native::runtime::ray::organization::Cut]>>,
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pages: Option<pbr::virtual_geometry::Tree>,
    geometry: Geometry,
    context: NativeContext,
    count: u32,
    bounds: visibility::Bounds,
    extended: bool,
    vertices: usize,
    usable_faces: usize,
    uv_pattern: u32,
    // Only non-periodic, binary UV0 cards on micromap-capable devices
    // need a byte per triangle. Shading keeps using the original UVs.
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    opacity_faces: Option<Rc<[u8]>>,
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    opacity_charts: Option<Rc<crate::native::runtime::ray::opacity::charts::Charts>>,
    primitive_id: graphics::PrimitiveId,
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    cluster_width: u32,
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    ray_partition: Option<Rc<super::runtime::ray::cluster::Partition>>,
    // Stable across cuts of a single source, never across unrelated meshes.
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    lod: Option<Rc<super::runtime::ray::Lod>>,
    // Optional index-only levels. Each uses the bind vertex order, even
    // when its draw references a small subset of the animated stream.
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pose_levels: Option<Rc<deform::MeshLevels>>,
}
#[cfg(any(feature = "dx12", feature = "vulkan"))]
pub(super) const EMITTER_BLOCK_TRIANGLES: usize = 128;

#[cfg(any(feature = "dx12", feature = "vulkan"))]
fn emitter_bounds(vertices: &[Vertex], indices: &[u32]) -> Option<Rc<[[Vec3; 2]]>> {
    // Only retain a bounded table for meshes too large for one local
    // quadrature group. Larger assets keep the ordinary global proposal.
    let faces = indices.len() / 3;
    if !(1025..=64 * EMITTER_BLOCK_TRIANGLES).contains(&faces) {
        return None;
    }
    Some(
        indices
            .chunks(3 * EMITTER_BLOCK_TRIANGLES)
            .map(|block| {
                block.iter().fold(
                    [Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)],
                    |[lo, hi], &i| {
                        let position = Vec3::from(vertices[i as usize].position);
                        [lo.min(position), hi.max(position)]
                    },
                )
            })
            .collect::<Vec<_>>()
            .into(),
    )
}
fn triangle_numbers(indices: &[u32]) -> graphics::PrimitiveId {
    use graphics::PrimitiveId;
    if indices.iter().copied().eq(0..indices.len() as u32) {
        PrimitiveId::Sequential
    } else if indices
        .iter()
        .step_by(3)
        .copied()
        .eq(0..(indices.len() / 3) as u32)
    {
        // Only the first corner contributes a flat varying in a triangle list.
        PrimitiveId::Leading
    } else {
        PrimitiveId::Hardware
    }
}

fn invalid(reason: &str) -> NativeError {
    NativeError::Recording(reason.into())
}
impl Mesh {
    fn holds_exact(&self, geometry: &Rc<graphics::Geometry>) -> bool {
        match &self.geometry {
            Geometry::Fixed(g) => Rc::ptr_eq(g, geometry),
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            Geometry::Streamed(s) => s.holds_exact(geometry),
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            Geometry::Continuous(s) => s.holds(geometry),
        }
    }
    fn exact(&self) -> Result<Rc<graphics::Geometry>, NativeError> {
        self.exact_for(false)
    }
    fn exact_for(&self, clustered: bool) -> Result<Rc<graphics::Geometry>, NativeError> {
        #[cfg(feature = "metal")]
        let _ = clustered;
        match &self.geometry {
            Geometry::Fixed(g) => Ok(Rc::clone(g)),
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            Geometry::Streamed(s) => s.exact(&self.context),
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            Geometry::Continuous(s) => s.exact(&self.context, clustered),
        }
    }
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    const fn stream(&self) -> Option<&Rc<pbr::virtual_geometry::streamed::Stream>> {
        match &self.geometry {
            Geometry::Fixed(_) | Geometry::Continuous(_) => None,
            Geometry::Streamed(s) => Some(s),
        }
    }
    // Raster can tolerate zero-area faces. A uniform ray endpoint must have
    // a defined area and normal. Check once while the indices are available.
    fn usable_faces(vertices: &[Vertex], indices: &[u32]) -> usize {
        indices
            .as_chunks::<3>()
            .0
            .iter()
            .filter(|tri| {
                let [a, b, c] = tri.map(|i| Vec3::from(vertices[i as usize].position));
                (b - a).cross(c - a).try_normalize().is_some()
            })
            .count()
    }
    // UV0 on cutout cards often cycles through the same corners of a unit square.
    // Four triangles fit in 24 bits. The high marker distinguishes a valid all-zero
    // pattern from an unsupported mesh. Check the complete index stream once.
    fn opacity_layout(
        vertices: &[Vertex],
        indices: &[u32],
        allow_faces: bool,
    ) -> (u32, Option<Box<[u8]>>) {
        let mut pattern = 1 << 24;
        let mut faces = Vec::new();
        let triangles = indices.as_chunks::<3>().0;
        for (i, face) in triangles.iter().enumerate() {
            let mut code = 0;
            for (j, &index) in face.iter().enumerate() {
                let [u, v] = vertices[index as usize].uv;
                if !matches!(u, 0. | 1.) || !matches!(v, 0. | 1.) {
                    return (0, None);
                }
                code |= (u as u32 | ((v as u32) << 1)) << (2 * j);
            }
            if i < 4 {
                pattern |= code << (6 * i);
            } else if !faces.is_empty() {
                faces.push(code as u8);
            } else if (pattern >> (6 * (i & 3))) & 63 != code {
                if !allow_faces {
                    return (0, None);
                }
                // Recover the complete periodic prefix without a second
                // vertex walk. Only non-periodic cards require a face table.
                faces.reserve_exact(triangles.len());
                faces.extend((0..i).map(|j| ((pattern >> (6 * (j & 3))) & 63) as u8));
                faces.push(code as u8);
            }
        }
        if faces.is_empty() {
            (pattern, None)
        } else {
            (0, Some(faces.into()))
        }
    }
    fn valid_vertex(v: &Vertex) -> bool {
        Vec3::from(v.position).is_finite()
            && Vec3::from(v.normal).try_normalize().is_some()
            && v.uv.iter().all(|v| v.is_finite())
    }

    fn validate(vertices: &[Vertex], indices: &[u32]) -> Result<(), NativeError> {
        if !MeshLayout::valid_size(vertices.len(), indices.len())
            || indices.iter().any(|&i| i as usize >= vertices.len())
            || !vertices.iter().all(Self::valid_vertex)
        {
            return Err(invalid(
                "mesh requires finite vertices, normals and valid triangle indices",
            ));
        }
        Ok(())
    }

    /// Upload an indexed triangle list once.
    /// # Errors
    /// Rejects malformed geometry, out-of-bounds indices and allocation failures.
    pub fn new(
        context: &NativeContext,
        vertices: &[Vertex],
        indices: &[u32],
    ) -> Result<Self, NativeError> {
        Self::upload(context, vertices, indices, None, ClusterSource::Original)
    }

    /// Remove unused and bit-identical static vertices before upload. Keeps
    /// triangle order, winding, UV seams and hard normals. Returns the number
    /// of removed vertices. Only use for meshes with no external vertex IDs,
    /// animation, parallel attributes or provoking-vertex requirements.
    ///
    /// # Errors
    /// Rejects invalid vertex data or topology without changing either array.
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub fn deduplicate_static(
        vertices: &mut Vec<Vertex>,
        indices: &mut [u32],
    ) -> Result<usize, NativeError> {
        Self::validate(vertices, indices)?;
        let (count, remap) = meshopt::generate_vertex_remap(vertices, Some(indices));
        let removed = vertices.len() - count;
        if removed != 0 {
            let mut packed = vec![vertices[0]; count];
            for (&v, &index) in vertices.iter().zip(&remap) {
                if index != u32::MAX {
                    packed[index as usize] = v;
                }
            }
            for i in indices {
                *i = remap[*i as usize];
            }
            *vertices = packed;
        }
        Ok(removed)
    }

    /// Upload an immutable mesh with one user-defined cluster label per triangle.
    /// Equal labels within the mesh form a cluster, even for nonadjacent faces.
    /// Rasterization and both ray modes keep the original triangle numbers.
    /// Only RTX Mega Geometry uses these groups to build acceleration structures.
    /// # Errors
    /// Rejects invalid geometry, missing labels, clusters above 256 triangles
    /// or 256 distinct vertex indices, and allocation failures.
    pub fn with_ray_clusters(
        context: &NativeContext,
        vertices: &[Vertex],
        indices: &[u32],
        attributes: Option<&[pbr::Attributes]>,
        cluster_ids: &[u32],
    ) -> Result<Self, NativeError> {
        Self::upload(
            context,
            vertices,
            indices,
            attributes,
            ClusterSource::Labels(cluster_ids),
        )
    }

    fn upload(
        context: &NativeContext,
        vertices: &[Vertex],
        indices: &[u32],
        attributes: Option<&[pbr::Attributes]>,
        groups: ClusterSource<'_>,
    ) -> Result<Self, NativeError> {
        let layout = MeshLayout::inspect(
            vertices,
            indices,
            attributes.is_some(),
            CutoutSupport::new(context),
        )?;
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        let layout = if context.adapter.ray_queries()
            && attributes.is_some_and(|a| a.iter().all(|v| v.color[3] == 1.0))
        {
            let mut layout = layout;
            layout.cache_unit_alpha_uvs(vertices, indices);
            layout
        } else {
            layout
        };
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        let settings = context.mega_geometry_settings();
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        let custom = {
            use super::runtime::ray::cluster::Partition;
            match groups {
                ClusterSource::Labels(ids)
                | ClusterSource::SharedPage {
                    labels: Some(ids), ..
                } => Some(Partition::create(
                    indices,
                    ids,
                    layout.opacity_faces.as_deref(),
                )),
                ClusterSource::Spatial | ClusterSource::Continuous
                    if indices.len() > settings.implicit_width() as usize * 3 =>
                {
                    Some(Partition::create(
                        indices,
                        &ray_clusters::spatial(vertices, indices, settings)?,
                        layout.opacity_faces.as_deref(),
                    ))
                }
                _ => None,
            }
            .transpose()
            .map_err(NativeError::Recording)?
        };
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        let stored = custom
            .as_ref()
            .map_or(indices, |(_, buffer)| buffer.as_slice());
        #[cfg(feature = "metal")]
        let stored = {
            if let ClusterSource::Labels(_) = groups {
                return Err(invalid("RTX Mega Geometry requires DX12 or Vulkan"));
            }
            indices
        };
        let fixed = || {
            let packed;
            let bytes = if let Some(extra) = attributes {
                packed = pbr::pack_vertices(vertices, extra)?;
                bytemuck::cast_slice(&packed)
            } else {
                bytemuck::cast_slice(vertices)
            };
            let data = bytemuck::cast_slice(stored);
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            let upload = if let ClusterSource::SharedPage { streams, .. } = groups {
                context.adapter.upload_page_geometry(bytes, data, streams)
            } else {
                context.adapter.upload_fixed_geometry(bytes, data)
            };
            #[cfg(feature = "metal")]
            let upload = context.adapter.upload_geometry(bytes, data);
            upload
                .map(|g| Geometry::Fixed(Rc::new(g)))
                .map_err(NativeError::Recording)
        };
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        let geometry = match groups {
            ClusterSource::Continuous => {
                Geometry::Continuous(Rc::new(pbr::virtual_geometry::shared::Source::new(
                    vertices, indices, attributes, stored, settings,
                )?))
            }
            ClusterSource::SharedPage {
                bind: Some(bind), ..
            } => Geometry::Fixed(Rc::new(
                context
                    .adapter
                    .upload_indices(bind, bytemuck::cast_slice(stored))
                    .map_err(NativeError::Recording)?,
            )),
            _ => fixed()?,
        };
        #[cfg(feature = "metal")]
        let geometry = fixed()?;
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        if !matches!(groups, ClusterSource::Original)
            && let Geometry::Fixed(g) = &geometry
        {
            g.account(&context.mega_geometry.geometry);
        }
        let mesh = layout.finish(context, geometry);
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        let mesh = {
            let mut mesh = mesh;
            if matches!(&mesh.geometry, Geometry::Fixed(_)) {
                mesh.emitter_bounds = emitter_bounds(vertices, indices);
            }
            if !context.adapter.ray_queries() {
                mesh.software = Some(Rc::new(hybrid::Source::new(vertices, stored, attributes)?));
            }
            if let Some((partition, _)) = custom {
                mesh.ray_partition = Some(partition);
                mesh.cluster_width = super::runtime::ray::cluster::TRIANGLES;
            }
            mesh.lod = matches!(groups, ClusterSource::Continuous).then(Rc::default);
            mesh
        };
        Ok(mesh)
    }
}

#[test]
fn cutout_uv_pattern_requires_exact_periodic_indexed_corners() {
    let mut vertices = [[0., 1.], [1., 0.], [1., 1.], [0., 0.]].map(|uv| Vertex {
        position: [0.; 3],
        normal: [0., 1., 0.],
        uv,
    });
    let mut indices = [0, 1, 2, 0, 2, 3, 3, 1, 2, 1, 0, 3].repeat(3);
    let (pattern, faces) = Mesh::opacity_layout(&vertices, &indices, true);
    assert!(faces.is_none());
    assert_ne!(pattern, 0);
    for (prim, tri) in indices.as_chunks::<3>().0.iter().enumerate() {
        let corners = pattern >> (6 * (prim & 3));
        for (i, &vertex) in tri.iter().enumerate() {
            let bits = corners >> (2 * i);
            assert_eq!(
                [(bits & 1) as f32, ((bits >> 1) & 1) as f32],
                vertices[vertex as usize].uv
            );
        }
    }
    assert_ne!(Mesh::opacity_layout(&vertices, &[3, 3, 3], true).0, 0);
    *indices.last_mut().unwrap() = 0;
    assert_eq!(Mesh::opacity_layout(&vertices, &indices, false), (0, None));
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    {
        let (pattern, faces) = Mesh::opacity_layout(&vertices, &indices, true);
        assert_eq!(pattern, 0);
        let codes = faces.unwrap();
        assert_ne!(codes[3], codes[11]);
        assert_eq!(codes[3], codes[7]);
        for (&code, face) in codes.iter().zip(indices.chunks_exact(3)) {
            for (i, &v) in face.iter().enumerate() {
                let bits = code >> (2 * i);
                assert_eq!(
                    vertices[v as usize].uv,
                    [f32::from(bits & 1), f32::from((bits >> 1) & 1)]
                );
            }
        }
    }
    vertices[2].uv[1] = 1.0_f32.next_down();
    assert_eq!(Mesh::opacity_layout(&vertices, &indices[..3], false).0, 0);
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    assert!(Mesh::opacity_layout(&vertices, &indices, true).1.is_none());
}

/// The first forward pass uses bilinear clamped texture sampling and depth-writing
/// opaque surfaces. Albedo is premultiplied sRGB, tint is straight RGBA.
#[derive(Clone, Copy)]
pub struct Instance<'a> {
    pub mesh: &'a Mesh,
    pub model: Mat4,
    pub albedo: &'a NativeTexture,
    pub tint: [f32; 4],
}

/// Right-handed camera looking down negative Z. Angles are in radians.
#[derive(Clone, Copy)]
pub struct View {
    pub camera: Mat4,
    pub vertical_fov: f32,
    pub near: f32,
    pub far: f32,
}
impl Default for View {
    fn default() -> Self {
        Self {
            camera: Mat4::from_translation(Vec3::new(0., 0., -3.)),
            vertical_fov: std::f32::consts::FRAC_PI_3,
            near: 0.1,
            far: 100.,
        }
    }
}

/// One independently resizable view. A zero dimension suspends submission.
/// Resources are allocated lazily and reused until the extent changes.
#[allow(
    clippy::struct_excessive_bools,
    reason = "Independent view features and asynchronous material compilation"
)]
pub struct Renderer3D {
    surface: Option<(graphics::SurfaceKey, Rc<graphics::Surface>)>,
    progressive: bool,
    material_pending: bool,
    debug: DebugView,
    effects: pbr::Effects,
    particles: particles::System,
    curves: curves::System,
    spatial: supersample::Spatial,
    resolution: resolution::Resolution,
    pbr: Option<pbr::Targets>,
    ray_plugins: Vec<Box<dyn pbr::plugins::RayPlugin>>,
    ray_display: pbr::RayDisplay,
    ray_streaming: bool,
    ray_preparation: Option<sampling::SamplingDevice>,
    ray_metering: Option<pbr::RayMetering>,
    ray_view: pbr::RayView,
    rays: Option<Box<pbr::rays::Viewport>>,
    path_entry: Option<sampling::scene::PathEntry>,
    path_tuning: sampling::scene::PathTuning,
    ray_environment: Option<sampling::scene::GpuEnvironment>,
    sky: Option<pbr::sky::Cache>,
    clouds: pbr::CloudLayer,
    async_sky: bool,
    ocean: Option<pbr::ocean::Field>,
    visibility: pbr::indirect::Cache,
    indirect_threshold: usize,
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    shared_geometry: pbr::virtual_geometry::shared::Pool,
    // Raw Vulkan attachments must be destroyed before the last device owner.
    context: NativeContext,
}
// Every accepted pass owns a separate queue ticket. Returning a later
// recording error without retiring the prefix strands its GPU allocations.
fn record_passes(
    record: impl FnOnce(&mut Vec<NativeSubmission>) -> Result<(), NativeError>,
) -> Result<Vec<NativeSubmission>, NativeError> {
    let mut work = Vec::new();
    if let Err(error) = record(&mut work) {
        let mut first_error = None;
        for receipt in work {
            if let Err(e) = receipt.wait() {
                first_error.get_or_insert(e);
            }
        }
        return Err(first_error.unwrap_or(error));
    }
    Ok(work)
}

impl Renderer3D {
    /// Minimum number of PBR instances for GPU visibility. The default
    /// amortizes dispatch overhead over 1024 instances. One enables small
    /// scenes, and `usize::MAX` selects host culling for comparison. Device
    /// limits and separate virtual meshlet traversal still take precedence.
    pub fn set_gpu_visibility_threshold(&mut self, minimum: usize) {
        self.indirect_threshold = minimum.max(1);
    }
    /// Opt into temporary fixed-material rendering while the graph shader
    /// compiles. Offline captures and games default to exact first frames.
    pub const fn set_progressive_materials(&mut self, enable: bool) {
        self.progressive = enable;
    }
    #[must_use]
    pub const fn material_pending(&self) -> bool {
        self.material_pending
    }
    #[must_use]
    pub fn new(context: &NativeContext) -> Self {
        Self {
            surface: None,
            context: context.clone(),
            progressive: false,
            material_pending: false,
            debug: DebugView::Color,
            effects: pbr::Effects::default(),
            particles: particles::System::default(),
            curves: curves::System::default(),
            spatial: supersample::Spatial::default(),
            resolution: resolution::Resolution::default(),
            pbr: None,
            ray_plugins: Vec::new(),
            ray_display: pbr::RayDisplay::default(),
            ray_streaming: false,
            ray_preparation: None,
            ray_metering: None,
            ray_view: pbr::RayView::Beauty,
            rays: None,
            path_entry: None,
            path_tuning: sampling::scene::PathTuning::default(),
            ray_environment: None,
            sky: None,
            clouds: pbr::CloudLayer::default(),
            async_sky: false,
            ocean: None,
            visibility: pbr::indirect::Cache::default(),
            indirect_threshold: 1024,
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            shared_geometry: pbr::virtual_geometry::shared::Pool::default(),
        }
    }

    /// Render into an existing same-context RGBA8 image. Zero size pauses
    /// the view without changing the destination or its tracked version.
    /// # Errors
    /// Rejects invalid cameras, transforms, device mismatch and texture feedback.
    pub fn render(
        &mut self,
        target: &NativeTexture,
        size: [u32; 2],
        view: View,
        instances: &[Instance<'_>],
    ) -> Result<Option<NativeSubmission>, NativeError> {
        self.forward(target, size, view, instances, 1)
    }

    /// Resolve hardware color and depth coverage before UI composition.
    /// # Errors
    /// Rejects unsupported counts and invalid cameras, draws or targets.
    pub fn render_msaa(
        &mut self,
        target: &NativeTexture,
        size: [u32; 2],
        view: View,
        instances: &[Instance<'_>],
        msaa: Msaa,
    ) -> Result<Option<NativeSubmission>, NativeError> {
        self.forward(target, size, view, instances, msaa.samples())
    }

    fn forward(
        &mut self,
        target: &NativeTexture,
        size: [u32; 2],
        view: View,
        instances: &[Instance<'_>],
        samples: u32,
    ) -> Result<Option<NativeSubmission>, NativeError> {
        if size.contains(&0) {
            return Ok(None);
        }
        let projection = view.matrices(size)?;
        self.rasterize(
            target,
            graphics::SurfaceKey {
                size,
                blend: true,
                program: graphics::Program::Basic,
                hdr: false,
                samples,
            },
            projection,
            instances.iter().copied(),
        )
        .map(Some)
    }
}

impl View {
    fn matrices(self, size: [u32; 2]) -> Result<Mat4, NativeError> {
        if !(self.near > 0.
            && self.far > self.near
            && self.far.is_finite()
            && self.vertical_fov > 0.
            && self.vertical_fov < std::f32::consts::PI
            && self.camera.inverse().is_finite())
        {
            return Err(invalid("invalid perspective camera"));
        }
        let projection = glam::camera::rh::proj::directx::perspective(
            self.vertical_fov,
            size[0] as f32 / size[1] as f32,
            self.near,
            self.far,
        ) * self.camera;
        if !projection.is_finite() {
            return Err(invalid("non-finite camera projection"));
        }
        Ok(projection)
    }
}

impl Renderer3D {
    fn rasterize<'a>(
        &mut self,
        target: &NativeTexture,
        key: graphics::SurfaceKey,
        projection: Mat4,
        instances: impl ExactSizeIterator<Item = Instance<'a>>,
    ) -> Result<NativeSubmission, NativeError> {
        let size = key.size;
        let device = &self.context.adapter;
        if target.size != size
            || !device.same_device(&target.context.adapter)
            || target.array
            || target.format != crate::ShaderTextureFormat::Rgba8Unorm
        {
            return Err(invalid(
                "3D target must match the view size, device and RGBA8 format",
            ));
        }
        let mut batch = ComputeBatch::new();
        let output = batch
            .import_texture(target)
            .map_err(NativeError::Recording)?;
        let mut draws = Vec::with_capacity(instances.len());
        for instance in instances {
            let texture = instance.albedo;
            if instance.mesh.extended
                || !device.same_device(&instance.mesh.context.adapter)
                || !device.same_device(&texture.context.adapter)
                || texture.aliases(target)
                || texture.array
                || texture.format != crate::ShaderTextureFormat::Rgba8Unorm
            {
                return Err(invalid("3D input device, format or feedback mismatch"));
            }
            let clip = projection * instance.model;
            let normal = instance.model.inverse().transpose();
            if !normal.is_finite()
                || !clip.is_finite()
                || !instance.tint.iter().all(|v| (0.0..=1.).contains(v))
            {
                return Err(invalid("invalid model transform or tint"));
            }
            let texture = batch
                .import_texture(texture)
                .map_err(NativeError::Recording)?;
            if instance.mesh.bounds.outside(clip) {
                continue;
            }
            let [x, y, z, w] = clip.to_cols_array_2d();
            let constants = [
                x,
                y,
                z,
                w,
                normal.x_axis.to_array(),
                normal.y_axis.to_array(),
                normal.z_axis.to_array(),
                instance.tint,
            ];
            draws.push(graphics::Draw {
                geometry: instance.mesh.exact()?,
                count: instance.mesh.count,
                texture,
                stream: None,
                prior: None,
                meshlets: None,
                candidates: None,
                constants,
            });
        }
        let surface = if let Some((previous, surface)) = &self.surface
            && *previous == key
        {
            Rc::clone(surface)
        } else {
            let surface = Rc::new(
                device
                    .graphics_surface(key, &self.context.pipelines)
                    .map_err(NativeError::Recording)?,
            );
            self.surface = Some((key, Rc::clone(&surface)));
            surface
        };
        batch.graphics = Some(Rc::new(graphics::Pass {
            surface_inputs: None,
            indirect: None,
            meshlet_args: None,
            surface,
            draws,
            target: output,
        }));
        self.context.submit_compute(&batch)
    }
}
