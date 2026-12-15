//! Indexed forward rendering with a persistent depth attachment. Host/ECS
//! data is borrowed each frame. Immutable mesh buffers outlive individual views.
use super::{
    NativeContext, NativeError, NativeSubmission, NativeTexture,
    runtime::{compute::ComputeBatch, graphics},
};
pub use glam::{Mat4, Vec3};
use std::rc::Rc;

mod aa;
pub mod curves;
mod resolution;
mod supersample;
pub use resolution::SuperResolution;
pub use supersample::Supersampling;
pub mod deform;
#[cfg(test)]
pub(crate) mod lifetime_tests;
mod lighting;
pub mod particles;
pub mod pbr;
pub use aa::Msaa;
pub use lighting::{AddressMode, DebugView, Lighting, LitInstance, Material};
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
}

/// Immutable geometry shared by instances. Streamed meshes only pin coarse pages.
pub struct Mesh {
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pages: Option<pbr::virtual_geometry::Tree>,
    geometry: Geometry,
    context: NativeContext,
    count: u32,
    bounds: visibility::Bounds,
    extended: bool,
    vertices: usize,
}
fn invalid(reason: &str) -> NativeError {
    NativeError::Recording(reason.into())
}
impl Mesh {
    fn exact(&self) -> Result<Rc<graphics::Geometry>, NativeError> {
        match &self.geometry {
            Geometry::Fixed(g) => Ok(Rc::clone(g)),
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            Geometry::Streamed(s) => s.exact(&self.context),
        }
    }
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    const fn stream(&self) -> Option<&Rc<pbr::virtual_geometry::streamed::Stream>> {
        match &self.geometry {
            Geometry::Fixed(_) => None,
            Geometry::Streamed(s) => Some(s),
        }
    }
    fn validate(vertices: &[Vertex], indices: &[u32]) -> Result<(), NativeError> {
        if indices.is_empty()
            || !indices.len().is_multiple_of(3)
            || std::mem::size_of_val(vertices) > u32::MAX as usize
            || std::mem::size_of_val(indices) > u32::MAX as usize
            || indices.iter().any(|&i| i as usize >= vertices.len())
            || vertices.iter().any(|v| {
                !Vec3::from(v.position).is_finite()
                    || Vec3::from(v.normal).try_normalize().is_none()
                    || !v.uv.iter().all(|v| v.is_finite())
            })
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
        Self::upload(context, vertices, indices, None)
    }
    fn upload(
        context: &NativeContext,
        vertices: &[Vertex],
        indices: &[u32],
        attributes: Option<&[pbr::Attributes]>,
    ) -> Result<Self, NativeError> {
        Self::validate(vertices, indices)?;
        let packed;
        let bytes = if let Some(extra) = attributes {
            packed = pbr::pack_vertices(vertices, extra)?;
            bytemuck::cast_slice(&packed)
        } else {
            bytemuck::cast_slice(vertices)
        };
        let geometry = context
            .adapter
            .upload_geometry(bytes, bytemuck::cast_slice(indices))
            .map_err(NativeError::Recording)?;
        Ok(Self {
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            pages: None,
            geometry: Geometry::Fixed(Rc::new(geometry)),
            context: context.clone(),
            count: indices.len() as u32,
            bounds: visibility::Bounds::from_indexed(vertices, indices),
            vertices: vertices.len(),
            extended: attributes.is_some(),
        })
    }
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
    /// World-space direction from the surface toward the light.
    pub light: Vec3,
}
impl Default for View {
    fn default() -> Self {
        Self {
            camera: Mat4::from_translation(Vec3::new(0., 0., -3.)),
            vertical_fov: std::f32::consts::FRAC_PI_3,
            near: 0.1,
            far: 100.,
            light: Vec3::Z,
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
    lighting: Option<lighting::Plan>,
    progressive: bool,
    material_pending: bool,
    debug: DebugView,
    effects: pbr::Effects,
    particles: particles::System,
    curves: curves::System,
    specular_filter: bool,
    planar_reflections: bool,
    spatial: supersample::Spatial,
    resolution: resolution::Resolution,
    pbr: Option<pbr::Targets>,
    sky: Option<pbr::sky::Cache>,
    clouds: pbr::CloudLayer,
    async_sky: bool,
    ocean: Option<pbr::ocean::Field>,
    ray_denoiser: pbr::trace::ReconstructionMode,
    paths: Option<pbr::trace::gpu::path::Live>,
    rays: Option<pbr::trace::gpu::hybrid::Hybrid>,
    ray_budget: pbr::trace::RayBudget,
    visibility: pbr::indirect::Cache,
    indirect_threshold: usize,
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
            lighting: None,
            progressive: false,
            material_pending: false,
            debug: DebugView::Lit,
            effects: pbr::Effects::default(),
            particles: particles::System::default(),
            curves: curves::System::default(),
            specular_filter: true,
            planar_reflections: false,
            spatial: supersample::Spatial::default(),
            resolution: resolution::Resolution::default(),
            pbr: None,
            sky: None,
            clouds: pbr::CloudLayer::default(),
            async_sky: false,
            ocean: None,
            ray_denoiser: pbr::trace::ReconstructionMode::Nrd,
            paths: None,
            rays: None,
            ray_budget: pbr::trace::RayBudget::default(),
            visibility: pbr::indirect::Cache::default(),
            indirect_threshold: 1024,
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
        let (projection, light) = view.matrices(size)?;
        self.rasterize(
            target,
            graphics::SurfaceKey {
                guides: false,
                size,
                blend: true,
                program: graphics::Program::Basic,
                hdr: false,
                samples,
            },
            projection,
            instances.iter().map(|&i| (i, light.to_array())),
        )
        .map(Some)
    }
}

impl View {
    fn matrices(self, size: [u32; 2]) -> Result<(Mat4, Vec3), NativeError> {
        if !(self.near > 0.
            && self.far > self.near
            && self.far.is_finite()
            && self.vertical_fov > 0.
            && self.vertical_fov < std::f32::consts::PI
            && self.camera.inverse().is_finite())
        {
            return Err(invalid("invalid perspective camera"));
        }
        let light = self
            .light
            .try_normalize()
            .ok_or_else(|| invalid("invalid light direction"))?;
        let projection = glam::camera::rh::proj::directx::perspective(
            self.vertical_fov,
            size[0] as f32 / size[1] as f32,
            self.near,
            self.far,
        ) * self.camera;
        if !projection.is_finite() {
            return Err(invalid("non-finite camera projection"));
        }
        Ok((projection, light))
    }
}

impl Renderer3D {
    // The forward and deferred passes share transforms, clipping, depth and
    // texture lifetime. The last three scalar lanes select the fragment output.
    fn rasterize<'a>(
        &mut self,
        target: &NativeTexture,
        key: graphics::SurfaceKey,
        projection: Mat4,
        instances: impl ExactSizeIterator<Item = (Instance<'a>, [f32; 3])>,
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
        for (instance, parameters) in instances {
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
            // Test the current pass projection. Objects outside the camera
            // can still contribute to a light's shadow map.
            let texture = batch
                .import_texture(texture)
                .map_err(NativeError::Recording)?;
            if instance.mesh.bounds.outside(clip) {
                continue;
            }
            let [x, y, z, w] = clip.to_cols_array_2d();
            let mut constants = [
                x,
                y,
                z,
                w,
                normal.x_axis.to_array(),
                normal.y_axis.to_array(),
                normal.z_axis.to_array(),
                instance.tint,
            ];
            for i in 0..3 {
                constants[4 + i][3] = parameters[i];
            }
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
            lighting: None,
            indirect: None,
            meshlet_args: None,
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            regions: Vec::new(),
            surface,
            draws,
            target: output,
            guides: None,
        }));
        self.context.submit_compute(&batch)
    }
}
