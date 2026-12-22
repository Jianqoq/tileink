//! Standalone primary queries with optional material attributes and motion history.
use super::super::resident::{params, texture};
use super::{QueryKernel, QueryKind, QueryView, Result, SamplingDevice, invalid};
use crate::{NativeShaderBatch, NativeSubmission, NativeTexture};
use glam::Mat4;
use std::rc::{Rc, Weak};

/// Use the actual projection including subpixel jitter, in [0,1] clip depth.
#[derive(Clone, Copy)]
pub struct PrimaryCamera {
    pub view_projection: Mat4,
    pub reverse_z: bool,
    pub mask: u8,
    /// Change on cuts, origin rebasing or incompatible camera history.
    pub generation: u64,
}
impl Default for PrimaryCamera {
    fn default() -> Self {
        Self {
            view_projection: Mat4::IDENTITY,
            reverse_z: false,
            mask: 255,
            generation: 0,
        }
    }
}
// Store the two clip-depth endpoints directly. For a short near plane,
// inverse.column(2) and inverse.column(3) almost cancel at z=1. Adding
// them after FP32 quantization moves the primary hit by a fraction of a
// pixel before reprojection. X/Y columns still encode ray differentials.
fn ray_basis(vp: Mat4) -> Mat4 {
    let mut inverse = vp.as_dmat4().inverse();
    inverse.z_axis += inverse.w_axis;
    inverse.as_mat4()
}

pub(super) fn matrices(vp: Mat4, previous: Option<Mat4>) -> Result<[[[f32; 4]; 4]; 2]> {
    if !vp.is_finite() || vp.determinant() == 0. {
        return Err(invalid("invalid camera matrix"));
    }
    let inv = ray_basis(vp);
    if !inv.is_finite() {
        return Err(invalid("nonfinite inverse projection"));
    }
    Ok([
        inv.transpose().to_cols_array_2d(),
        previous.unwrap_or(vp).transpose().to_cols_array_2d(),
    ])
}

/// Chosen once for a viewport. Public visibility buffers always include motion.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::native::scene3d) enum PrimaryLayout {
    Camera,
    Surface,
    Full,
}
impl PrimaryLayout {
    const fn planes(self) -> u32 {
        match self {
            Self::Camera => 0,
            Self::Surface => 3,
            Self::Full => 4,
        }
    }
}

pub struct GpuVisibility {
    device: SamplingDevice,
    size: [u32; 2],
    kernel: QueryKernel,
    moving: QueryKernel,
    hits: NativeTexture,
    // Only a private stream may alias the depth-tested ID texture.
    pub(super) raster_bits: Option<u32>,
    // A private Path pass has proved it can produce all requested guides
    // itself. Full remains the requested layout if a later frame needs it.
    pub(super) source: PrimarySource,
    pub(super) layout: PrimaryLayout,
    // A temporal consumer must reference the exact predecessor of this frame.
    pub(super) stream: Rc<()>,
    pub(super) serial: u64,
    spare: Option<NativeTexture>,
    debug: Option<super::diagnostic::Diagnostic>,
    motion: Option<super::motion::History>,
    prior_camera: Option<(PrimaryCamera, bool)>,
    material: Option<super::material::Evaluation>,
    materials_ready: bool,
    surface: Option<super::surface::Surfaces>,
    last: Option<(PrimaryCamera, Weak<()>)>,
}
impl GpuVisibility {
    // A hit slot can refer to a different instance after a scene edit.
    pub(super) fn matches_scene(&self, scene: &QueryView) -> bool {
        self.last
            .as_ref()
            .is_some_and(|(_, id)| id.ptr_eq(&Rc::downgrade(&scene.identity)))
    }
    pub(super) fn eye(&self) -> Result<[f32; 3]> {
        let (camera, _) = self
            .last
            .as_ref()
            .ok_or_else(|| invalid("missing light grid camera"))?;
        let inv = camera.view_projection.inverse();
        // In perspective the optical center maps to (0,0,z,0). Parallel
        // rays have no finite center so anchor the grid at the near plane.
        let h = if inv.z_axis.w == 0. {
            inv * glam::Vec4::new(0., 0., if camera.reverse_z { 1. } else { 0. }, 1.)
        } else {
            inv.z_axis
        };
        Ok((h.truncate() / h.w).to_array())
    }
    /// Optical center for perspective or viewing direction for parallel rays.
    pub(super) fn ray_origin(&self) -> Result<[f32; 4]> {
        let (camera, _) = self
            .last
            .as_ref()
            .ok_or_else(|| invalid("missing primary camera"))?;
        let homogeneous = camera.view_projection.inverse().z_axis;
        let source = if homogeneous.w == 0. {
            homogeneous.truncate().normalize().extend(0.)
        } else {
            (homogeneous.truncate() / homogeneous.w).extend(1.)
        };
        if !source.is_finite() {
            return Err(invalid("invalid projection for light reuse"));
        }
        Ok(source.to_array())
    }
    pub(super) const fn extent(&self) -> (&SamplingDevice, [u32; 2]) {
        (&self.device, self.size)
    }

    /// # Errors
    /// Unsupported ray query device, empty or oversized grid.
    pub fn new(d: &SamplingDevice, size: [u32; 2]) -> Result<Self> {
        Self::allocate(d, size, PrimaryLayout::Full, true)
    }
    pub(in crate::native::scene3d) fn for_view(
        d: &SamplingDevice,
        size: [u32; 2],
        layout: PrimaryLayout,
    ) -> Result<Self> {
        Self::allocate(d, size, layout, false)
    }
    fn allocate(
        d: &SamplingDevice,
        size: [u32; 2],
        layout: PrimaryLayout,
        public: bool,
    ) -> Result<Self> {
        let [w, h] = size;
        let limit = d.context.capabilities().max_texture_dimension;
        if !d.supports_ray_queries() || w == 0 || h == 0 || w > limit || h > limit / 4 {
            return Err(invalid("invalid primary visibility extent"));
        }
        Ok(Self {
            debug: None,
            motion: None,
            prior_camera: None,
            material: None,
            materials_ready: false,
            surface: None,
            device: d.clone(),
            size,
            kernel: QueryKernel::new(QueryKind::Primary(layout)),
            moving: QueryKernel::new(QueryKind::Moving),
            layout,
            raster_bits: None,
            source: PrimarySource::Rays,
            hits: texture(
                d,
                if public {
                    [w, h * layout.planes()]
                } else {
                    [1, 1]
                },
            )?,
            stream: Rc::new(()),
            serial: 0,
            spare: None,
            last: None,
        })
    }
    /// Select one diagnostic without retracing any rays. None frees its output.
    /// # Errors
    /// Missing prerequisite or failed allocation.
    pub fn inspect(&mut self, view: Option<super::DebugView>) -> Result<()> {
        let Some(view) = view else {
            self.debug = None;
            return Ok(());
        };
        view.validate(self.surfaces().is_some(), self.materials().is_some())?;
        if let Some(v) = self.debug.as_mut() {
            v.view = view;
        } else {
            self.debug = Some(super::diagnostic::Diagnostic::new(
                &self.device,
                self.size,
                view,
            )?);
        }
        Ok(())
    }
    #[must_use]
    pub fn debug_texture(&self) -> Option<&NativeTexture> {
        self.debug.as_ref().map(|v| &v.image)
    }
    /// Preserve previous transforms and posed vertex positions on the GPU.
    pub fn enable_motion(&mut self) {
        self.motion.get_or_insert_default();
    }
    /// Keep the old pose alive through the secondary-guide pass as well.
    pub fn enable_secondary_motion(&mut self) {
        self.motion.get_or_insert_default().keep_pose = true;
    }
    // Camera-only Path has no other motion consumer. A primary-only
    // filter still needs one snapshot after temporal reuse is disabled.
    pub(in crate::native::scene3d) fn set_pose_retention(&mut self, enabled: bool) {
        if enabled {
            self.enable_secondary_motion();
        } else if self.layout == PrimaryLayout::Camera {
            self.motion = None;
        } else if let Some(motion) = &mut self.motion {
            motion.release_retained();
        }
    }
    pub(super) fn prior_view(&self) -> Option<(PrimaryCamera, Option<&super::motion::Snapshot>)> {
        let (camera, changed) = self.prior_camera?;
        let pose = if changed {
            Some(self.motion.as_ref().filter(|m| m.keep_pose)?.retained()?)
        } else {
            None
        };
        Some((camera, pose))
    }
    /// Upload factors and index resident atlas images only when materials change.
    /// # Errors
    /// Invalid maps, unsupported descriptor count, or oversized result.
    pub fn set_materials(
        &mut self,
        atlas: &crate::scene3d::pbr::Atlas,
        materials: &[crate::scene3d::pbr::Material],
    ) -> Result<()> {
        self.request_materials(atlas, materials, super::MaterialOutput::Full, None)
    }
    /// A resident demand texture can be overwritten by the producer each frame.
    /// Unrequested pixels and misses are cleared, including after a mask change.
    /// # Errors
    /// Rejects invalid material data, foreign devices and mismatched masks.
    pub fn request_materials(
        &mut self,
        atlas: &crate::scene3d::pbr::Atlas,
        materials: &[crate::scene3d::pbr::Material],
        output: super::MaterialOutput,
        mask: Option<&NativeTexture>,
    ) -> Result<()> {
        let m = super::material::Evaluation::new(
            &self.device,
            self.size,
            atlas,
            materials,
            Some(output),
            mask,
            self.material.as_ref(),
        )?;
        self.enable_surfaces()?;
        self.material = Some(m);
        self.materials_ready = false;
        Ok(())
    }
    pub(in crate::native::scene3d) fn sync_palette(
        &mut self,
        scene: &crate::scene3d::pbr::Scene<'_>,
        need_screen: bool,
    ) -> Result<bool> {
        if let Some(p) = &self.material
            && p.image().is_some() == need_screen
            && p.matches(scene.atlas, scene.materials)?
        {
            return Ok(false);
        }
        if need_screen {
            self.request_materials(
                scene.atlas,
                scene.materials,
                super::MaterialOutput::Core,
                None,
            )?;
        } else {
            self.material = Some(super::material::Evaluation::new(
                &self.device,
                self.size,
                scene.atlas,
                scene.materials,
                None,
                None,
                self.material.as_ref(),
            )?);
            self.materials_ready = false;
            self.surface = None;
        }
        Ok(true)
    }
    pub(super) fn palette(&self) -> Result<&super::material::Evaluation> {
        self.material
            .as_ref()
            .filter(|_| self.materials_ready)
            .ok_or_else(|| invalid("missing current path materials"))
    }
    // Raw rows 7..11 reconstruct a ray footprint from the actual
    // off-axis projection. Preserve the same rows in replay and tracing.
    pub(super) fn ray_frame(&self) -> Result<[[u32; 4]; 5]> {
        let vp = self
            .last
            .as_ref()
            .ok_or_else(|| invalid("missing primary camera"))?
            .0
            .view_projection;
        let inverse = ray_basis(vp).transpose().to_cols_array_2d();
        Ok([
            inverse[0],
            inverse[1],
            inverse[2],
            inverse[3],
            vp.transpose().w_axis.to_array(),
        ]
        .map(|r| r.map(f32::to_bits)))
    }
    pub(super) fn snapshot(&self) -> Option<(Mat4, Weak<()>)> {
        self.last
            .as_ref()
            .map(|(camera, scene)| (camera.view_projection, Weak::clone(scene)))
    }
    pub(super) fn camera_flags(&self) -> Result<[u32; 2]> {
        let c = self
            .last
            .as_ref()
            .ok_or_else(|| invalid("missing primary camera"))?
            .0;
        Ok([u32::from(c.reverse_z), u32::from(c.mask)])
    }
    pub(super) fn cone(&self) -> Result<[u32; 4]> {
        let (camera, _) = self
            .last
            .as_ref()
            .ok_or_else(|| invalid("missing camera"))?;
        let inv = camera.view_projection.as_dmat4().inverse();
        let w = inv.z_axis.w;
        let scale = if w == 0. {
            inv.w_axis.w.abs()
        } else {
            let eye = inv.z_axis.truncate() / w;
            (inv.w_axis.truncate() - eye * inv.w_axis.w).length()
        };
        let pixel = (inv.x_axis.truncate().length() / f64::from(self.size[0]))
            .max(inv.y_axis.truncate().length() / f64::from(self.size[1]));
        let diameter = (2. * pixel / scale) as f32;
        if !diameter.is_finite() {
            return Err(invalid("invalid ray cone"));
        }
        Ok([diameter.to_bits(), u32::from(w != 0.), 0, 0])
    }
    pub(super) fn current_materials(&self) -> Option<&NativeTexture> {
        self.materials().filter(|_| self.materials_ready)
    }
    /// Full 4 by 4 atlas or Core 2 by 2 subset (full indices 0,1,12,14).
    #[must_use]
    pub fn materials(&self) -> Option<&NativeTexture> {
        self.material.as_ref()?.image()
    }
    /// Schedule geometry reconstruction immediately after visibility.
    /// # Errors
    /// The device must support a 3 by 3 atlas of the output extent.
    pub fn enable_surfaces(&mut self) -> Result<()> {
        if self.surface.is_none() {
            self.surface = Some(super::surface::Surfaces::new(
                &self.device,
                self.size,
                false,
            )?);
        }
        Ok(())
    }
    /// Select a 2x2 packed atlas or restore full precision. The primary
    /// hit, positions and motion always retain their original precision.
    /// # Errors
    /// Fails if the selected atlas exceeds the device extent.
    pub fn set_packed_surfaces(&mut self, packed: bool) -> Result<()> {
        let w = self.size[0].saturating_mul(if packed { 2 } else { 3 });
        if self.surfaces().is_none_or(|t| t.size().0 != w) {
            self.surface = Some(super::surface::Surfaces::new(
                &self.device,
                self.size,
                packed,
            )?);
        }
        Ok(())
    }
    /// Nine tiles in full precision or four packed tiles, row major. Normal + front sign, tangent + handedness, color,
    /// UV01, UV23, ddx UV01/23 and ddy UV01/23. Misses are zeroed.
    #[must_use]
    pub fn surfaces(&self) -> Option<&NativeTexture> {
        self.surface.as_ref().map(|v| &v.image)
    }
    /// Four vertical RGBA32F planes. Facing world normal + distance from near
    /// plane, zero-based slot + primitive + barycentrics, previous minus current
    /// pixel motion, world position + hit validity.
    #[must_use]
    pub const fn hits(&self) -> &NativeTexture {
        &self.hits
    }
    /// # Errors
    /// Invalid camera, stale pose, foreign device, or command recording failure.
    pub fn run(&mut self, scene: &QueryView, camera: PrimaryCamera) -> Result<NativeSubmission> {
        self.submit_primary(scene, camera, None)
    }
    pub(in crate::native::scene3d) fn inline_lighting_allowed(
        &self,
        scene: &QueryView,
        lights: &super::GpuLights,
        surface_rr: bool,
    ) -> Result<bool> {
        let Some(m) = &self.material else {
            return Ok(false);
        };
        let context = &self.device.context;
        let supported = match context.backend() {
            crate::NativeBackend::Dx12 => true,
            #[cfg(feature = "vulkan")]
            crate::NativeBackend::Vulkan => context
                .adapter
                .supports_local_ray_generation(self.size.map(|v| v.next_multiple_of(8))),
            _ => false,
        };
        if !supported
            || scene.extended
            || !m.standard
            || m.has_solids
            || !m.base_map_only
            || !m.linear_repeat
            || !m.dark_emission
            || scene.material_count > m.solid_rows.len()
            || lights.base.active != 1
            || lights.extra.environment.is_none()
            || (!surface_rr && (m.has_glass || !m.rough_base || !scene.opacity.single_cutout()))
        {
            return Ok(false);
        }
        let set = lights.resolve(scene)?;
        if !lights.distant_only(&set) || set.active != 2 {
            return Ok(false);
        }
        if surface_rr {
            // Thin dielectric sheets can transmit without a medium stack.
            // The private RR receiver retains the full surface BSDF.
            return Ok(!scene.has_coverage() && set.mesh_ranges.is_empty());
        }
        // Both primary producers need the same exact level-zero taps.
        // Check their availability before deciding to omit the hit atlas.
        scene.opacity.prepare_taps()?;
        use super::transport_kernel::MaskSampling;
        Ok(MaskSampling::for_scene(scene, true, true) == MaskSampling::SingleCutout)
    }

    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    fn capture_poses(&mut self, scene: &QueryView) -> Result<Option<NativeSubmission>> {
        let Some(motion) = &mut self.motion else {
            return Ok(None);
        };
        // The visibility shader normally consumes the old pose before capture.
        // Inline lighting still needs that pose, so rotate on successful submit.
        motion.keep_pose = true;
        let mut raw = vec![0u8; 9 * 16];
        let Some(extent) = motion.append_table(scene, None, &mut raw)? else {
            return Ok(None);
        };
        let mut batch = NativeShaderBatch::new(&self.device.context);
        let settings = batch.buffer(bytemuck::bytes_of(&params(self.size)).to_vec())?;
        let meta = batch.buffer(raw)?;
        let bindings = scene.bind_masks(&mut batch, &[])?;
        motion.capture(
            &mut batch,
            &self.device,
            scene,
            [settings, meta, bindings[1], bindings[2]],
            extent,
        )?;
        Ok(Some(batch.submit()?))
    }
    fn submit_primary(
        &mut self,
        scene: &QueryView,
        camera: PrimaryCamera,
        raster: Option<(&NativeTexture, u32)>,
    ) -> Result<NativeSubmission> {
        if self.layout == PrimaryLayout::Camera {
            return Err(invalid("camera-only visibility cannot record a hit atlas"));
        }
        // A private surface atlas is lazy. Recreate it if the scene stops
        // supporting the ID path, including a material or light edit.
        if self.hits.size != [self.size[0], self.size[1] * self.layout.planes()] {
            self.hits = texture(
                &self.device,
                [self.size[0], self.size[1] * self.layout.planes()],
            )?;
            self.raster_bits = None;
            self.materials_ready = false;
        }
        let last = self.previous(scene, camera);
        let matrices = matrices(camera.view_projection, last.map(|(p, _)| p.view_projection))?;
        let mut raw = bytemuck::bytes_of(&matrices).to_vec();
        let revision = if last
            .is_some_and(|(_, k)| scene.geometry_parent.as_ref().is_some_and(|v| k.ptr_eq(v)))
        {
            scene.revision
        } else {
            0
        };
        // A scene parent guarantees stable slots and vertex layout. Retain
        // the old pose only until the primary query has consumed it.
        let prior = self
            .motion
            .as_ref()
            .and_then(|history| history.prior(scene, last.is_some()));
        // Only the camera-only fallback needs the changed-mesh bitmap. The
        // motion pass reconstructs positions from the prior pose itself.
        let changes = if self.layout == PrimaryLayout::Full && prior.is_none() && revision != 0 {
            scene.pose_changes()
        } else {
            &[]
        };
        // The motion table follows the eight matrix rows and camera row.
        let camera_row = raw.len();
        raw.extend_from_slice(&[0; 16]);
        let capture = if let Some(motion) = &self.motion {
            motion.append_table(scene, prior, &mut raw)?
        } else {
            None
        };
        let change_base = if changes.is_empty() {
            0
        } else {
            (raw.len() / 16) as u32
        };
        raw[camera_row..camera_row + 16].copy_from_slice(bytemuck::bytes_of(&[
            revision,
            u32::from(camera.mask),
            u32::from(camera.reverse_z),
            change_base,
        ]));
        raw.extend_from_slice(bytemuck::cast_slice(changes));
        raw.resize(raw.len().next_multiple_of(16), 0);
        let mut b = NativeShaderBatch::new(&self.device.context);
        let mut config = params(self.size);
        if let Some((_, bits)) = raster {
            config[0][2] = bits;
        }
        let mut args = vec![
            b.buffer(bytemuck::bytes_of(&config).to_vec())?,
            b.buffer(raw)?,
        ];
        let resources = scene.bind(&mut b)?;
        args.extend_from_slice(&resources);
        // A downstream consumer (including spatial/temporal reuse) can retain
        // the last output. Rotate only when needed and publish on success.
        let rotate = Rc::strong_count(&self.hits.state) > 1;
        let target = if rotate {
            if self
                .spare
                .as_ref()
                .is_none_or(|t| Rc::strong_count(&t.state) > 1)
            {
                self.spare = Some(texture(&self.device, self.hits.size)?);
            }
            self.spare
                .as_ref()
                .ok_or_else(|| invalid("missing visibility buffer"))?
        } else {
            &self.hits
        };
        let hits = b.overwrite_texture(target)?;

        if let Some((ids, _)) = raster {
            args.push(b.import_texture(ids)?);
        }
        let kernel = if let Some(image) = prior {
            args.push(b.import_texture(&image.texture)?);
            &mut self.moving
        } else {
            &mut self.kernel
        };
        args.push(hits);
        b.record(kernel.program(scene, self.size, raster.is_some())?, &args)?;
        if let (Some(motion), Some(extent)) = (&mut self.motion, capture) {
            if self.last.is_none() {
                b.prewarm(
                    self.moving.program(scene, self.size, raster.is_some())?,
                    scene.partition_count() != 0,
                );
            }
            motion.capture(
                &mut b,
                &self.device,
                scene,
                [args[0], args[1], resources[1], resources[2]],
                extent,
            )?;
        }
        if let Some(s) = &mut self.surface {
            s.record(
                &mut b,
                self.size,
                scene,
                &[args[0], args[1], hits, resources[1], resources[2]],
            )?;
            if let Some(m) = &self.material {
                let attributes = b.import_texture(&s.image)?;
                m.record(&mut b, args[0], hits, attributes, resources[2])?;
            }
        }
        if let Some(d) = &self.debug {
            d.record(
                &mut b,
                scene,
                hits,
                resources[2],
                self.surfaces(),
                self.materials(),
            )?;
        }
        let job = b.submit()?;
        self.raster_bits = None;
        self.publish(scene, camera, rotate);
        Ok(job)
    }
    fn previous(
        &self,
        scene: &QueryView,
        camera: PrimaryCamera,
    ) -> Option<&(PrimaryCamera, Weak<()>)> {
        self.last.as_ref().filter(|(p, k)| {
            p.generation == camera.generation
                && p.mask == camera.mask
                && p.reverse_z == camera.reverse_z
                && (k.ptr_eq(&Rc::downgrade(&scene.identity))
                    || scene.geometry_parent.as_ref().is_some_and(|v| k.ptr_eq(v)))
        })
    }
    pub(super) fn publish(&mut self, scene: &QueryView, camera: PrimaryCamera, rotate: bool) {
        if rotate && let Some(next) = &mut self.spare {
            std::mem::swap(&mut self.hits, next);
        }
        self.prior_camera = self
            .previous(scene, camera)
            .map(|(p, id)| (*p, !id.ptr_eq(&Rc::downgrade(&scene.identity))));
        if let Some(m) = &mut self.motion {
            m.publish(scene);
        }
        if self.last.is_some() && self.previous(scene, camera).is_none() {
            self.stream = Rc::new(());
        }
        self.serial = self.serial.wrapping_add(1);
        self.materials_ready = self.material.is_some();
        self.last = Some((camera, Rc::downgrade(&scene.identity)));
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::native::scene3d) enum PrimarySource {
    Rays,
    InlinePath,
    SurfacePath,
    Raster,
    Inline,
    Filter,
}
impl PrimarySource {
    pub(super) const fn traces_camera(self) -> bool {
        matches!(self, Self::InlinePath | Self::SurfacePath)
    }
}

// Choose one primary producer per live frame. A shared hit atlas is
// authoritative for allocation, reuse, transport and reconstruction.
// Receipts stay on the same queue. No readback or host wait between phases.
#[derive(Default)]
pub(in crate::native::scene3d) struct ViewBuffer {
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    raster: Option<super::Raster>,
}
impl ViewBuffer {
    pub(in crate::native::scene3d) const fn rasterized(&self) -> bool {
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        {
            self.raster.is_some()
        }
        #[cfg(not(any(feature = "dx12", feature = "vulkan")))]
        {
            false
        }
    }
    // Return logical attachment bytes per pixel, including retained depth.
    pub(in crate::native::scene3d) fn submit(
        &mut self,
        hits: &mut GpuVisibility,
        scene: &QueryView,
        camera: PrimaryCamera,
        source: PrimarySource,
        jobs: &mut Vec<NativeSubmission>,
        start: std::time::Instant,
    ) -> Result<u64> {
        hits.source = source;
        if hits.layout == PrimaryLayout::Camera || source.traces_camera() {
            // The integrator traces the camera ray. Animated meshes still
            // need the predecessor's vertices until guide generation finishes.
            matrices(camera.view_projection, None)?;
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            if hits.motion.is_some() {
                if let Some(job) = hits.capture_poses(scene)? {
                    jobs.push(job.measured("Scene build and pose history", start, 0));
                }
                if hits.hits.size != [1, 1] {
                    hits.hits = texture(&hits.device, [1, 1])?;
                    hits.spare = None;
                }
            }
            hits.publish(scene, camera, false);
            return Ok(0);
        }
        let bytes = 16 * u64::from(hits.layout.planes());
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        if source != PrimarySource::Rays {
            let inline = matches!(source, PrimarySource::Inline | PrimarySource::Filter)
                && hits
                    .material
                    .as_ref()
                    .is_some_and(|m| m.standard && !m.has_solids);
            // Reuse the resolved buffer only if no downstream pass needs a
            // fresh motion field. A compatible parent alone is insufficient:
            // a transform may have changed while preserving all hit IDs.
            if self.raster.is_some()
                && hits.raster_bits.is_some() == inline
                && hits.motion.is_none()
                && hits.materials_ready
                && hits.matches_scene(scene)
                && hits
                    .previous(scene, camera)
                    .is_some_and(|(old, _)| old.view_projection == camera.view_projection)
            {
                hits.publish(scene, camera, false);
                return Ok(if inline { 12 } else { bytes + 12 });
            }
            if let Some(bits) =
                super::Raster::prepare(&mut self.raster, &hits.device.context, scene, hits.size)?
            {
                let raster = self
                    .raster
                    .as_ref()
                    .ok_or_else(|| invalid("missing raster surface"))?;
                let (visibility, draws) = raster.draw(
                    scene,
                    camera.view_projection,
                    bits,
                    &hits
                        .material
                        .as_ref()
                        .ok_or_else(|| invalid("missing raster palette"))?
                        .solid_rows,
                )?;
                jobs.push(visibility.measured("Raster visibility", start, draws));
                if inline {
                    matrices(camera.view_projection, None)?;
                    let build = std::time::Instant::now();
                    if let Some(job) = hits.capture_poses(scene)? {
                        jobs.push(job.measured("Scene build and pose history", build, 0));
                    }
                    hits.hits = raster.ids().clone();
                    hits.raster_bits = Some(bits);
                    hits.spare = None;
                    hits.publish(scene, camera, false);
                    return Ok(12);
                }
                let resolve = std::time::Instant::now();
                jobs.push(
                    hits.submit_primary(scene, camera, Some((raster.ids(), bits)))?
                        .measured("G-buffer resolve", resolve, 0),
                );
                return Ok(bytes + 12);
            }
        }
        // A view may have just switched from opaque raster visibility
        // to ray-query coverage after a material edit.
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        {
            self.raster = None;
        }
        #[cfg(not(any(feature = "dx12", feature = "vulkan")))]
        let _ = source;
        jobs.push(
            hits.run(scene, camera)?
                .measured("Primary visibility", start, 0),
        );
        Ok(bytes)
    }
}
