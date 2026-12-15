//! Stable host IDs and per-view selection. A scene borrows shared immutable
//! assets and owns instance state. Each renderer owns its own view storage.
use super::{
    Lighting, LitInstance, LodChain, Mat4, Material, NativeContext, NativeError, NativeSubmission,
    NativeTexture, Renderer3D, View, invalid,
};
use std::collections::BTreeMap;

#[derive(Clone, Copy)]
pub struct SceneInstance<'a> {
    pub geometry: &'a LodChain<'a>,
    pub model: Mat4,
    pub material: Material<'a>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct RenderSettings {
    /// Bound on projected position error. Zero keeps the original mesh.
    pub max_error_pixels: f32,
    /// Logical attachment bytes for this view. Excludes external resources,
    /// allocation padding, retired frames and driver-private allocations.
    pub surface_budget: Option<u64>,
    /// Permit dropping shadows when they exceed the attachment budget.
    pub allow_shadow_fallback: bool,
}

#[derive(Clone, Copy, Debug, Default)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "Independent observations of enabled GPU passes and cache usage"
)]
pub struct SceneStats {
    pub revision: u64,
    /// Large PBR passes use GPU-generated instance lists and draw arguments.
    pub gpu_visibility: bool,
    /// Rigid instances using GPU traversal, compute raster and deferred attributes.
    pub streamed_instances: usize,
    /// Groups sharing a single graph traversal and a pair of raster launches.
    pub streamed_batches: usize,
    /// Bytes of model-space candidates transferred, excluding per-pass uniforms.
    pub candidate_bytes: u64,
    /// Resident candidate and virtual page payload bytes, excluding source meshes and allocator padding.
    pub resident_bytes: u64,
    /// Extra mesh levels eligible for projected-error selection on the GPU.
    pub lod_candidates: usize,
    /// Camera shading consumed a current-frame conservative hierarchical Z map.
    pub hierarchical_z: bool,
    /// Camera pages submitted in the conservative LOD overlap band.
    pub virtual_pages: usize,
    /// Meshlets offered to the GPU before frustum and depth rejection.
    pub meshlets: usize,
    /// Indexed arguments per virtual camera pass, including zero-count draws.
    pub meshlet_commands: usize,
    /// Index bytes newly uploaded by this view, excluding the shared source mesh.
    pub page_upload_bytes: u64,
    /// Per-mesh compressed source, counted once across shared instances.
    pub compressed_page_bytes: u64,
    /// Pending refinements still covered by their resident parent.
    pub page_fallbacks: usize,
    /// Indexed visibility results consumed plus streamed request bits issued.
    /// Shared streamed instances contribute only once per mesh.
    pub page_feedback: usize,
    pub culled: usize,
    pub simplified: usize,
    /// Selected triangles before multiplying by pass count. On a GPU-driven
    /// frame this is the submitted upper bound, prior to GPU rejection and LOD.
    pub triangles: u64,
    pub surface_bytes: u64,
    pub shadows: bool,
    /// A matching immutable caster set reused the previously submitted atlas.
    pub shadow_reused: bool,
    /// Actual atlas tiles rendered or retained, including punctual faces.
    pub shadow_redrawn: usize,
    pub shadow_cached: usize,
}

pub struct SceneFrame {
    pub submissions: Vec<NativeSubmission>,
    pub stats: SceneStats,
}
impl SceneFrame {
    /// Retire every pass, even when completion of an earlier pass fails.
    /// # Errors
    /// Reports the first completion error.
    pub fn wait(self) -> Result<SceneStats, NativeError> {
        let mut result = Ok(self.stats);
        for receipt in self.submissions {
            if let Err(e) = receipt.wait()
                && result.is_ok()
            {
                result = Err(e);
            }
        }
        result
    }
}

/// Persistent instances in deterministic ID order. Host IDs control the
/// tie-break order of coplanar draws. Multiple viewports may borrow the scene.
pub struct Scene3D<'a> {
    context: NativeContext,
    entries: BTreeMap<u64, SceneInstance<'a>>,
    revision: u64,
}
impl<'a> Scene3D<'a> {
    #[must_use]
    pub fn new(context: &NativeContext) -> Self {
        Self {
            context: context.clone(),
            entries: BTreeMap::new(),
            revision: 0,
        }
    }

    /// Insert or replace an instance. Failed changes leave the old value intact.
    /// # Errors
    /// Rejects foreign assets, invalid materials and singular transforms.
    pub fn set(&mut self, id: u64, instance: SceneInstance<'a>) -> Result<(), NativeError> {
        let device = &self.context.adapter;
        let m = instance.material;
        if instance.geometry.original.extended
            || !device.same_device(&instance.geometry.original.context.adapter)
            || !device.same_device(&m.albedo.context.adapter)
            || !instance.model.is_finite()
            || !instance.model.inverse().is_finite()
        {
            return Err(invalid("invalid scene asset or instance transform"));
        }
        m.validate()?;
        self.entries.insert(id, instance);
        self.revision = self.revision.wrapping_add(1);
        Ok(())
    }

    pub fn remove(&mut self, id: u64) -> bool {
        let removed = self.entries.remove(&id).is_some();
        if removed {
            self.revision = self.revision.wrapping_add(1);
        }
        removed
    }
    #[must_use]
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// Render this view, keeping potential off-camera casters. The returned
    /// stats report the effective shadow path and active attachment payload.
    /// # Errors
    /// Rejects mismatched devices, invalid quality settings, insufficient
    /// budget and any underlying recording or submission error.
    pub fn render(
        &self,
        renderer: &mut Renderer3D,
        target: &NativeTexture,
        size: [u32; 2],
        view: View,
        mut lighting: Lighting<'_>,
        settings: RenderSettings,
    ) -> Result<SceneFrame, NativeError> {
        let mut stats = SceneStats {
            revision: self.revision,
            ..SceneStats::default()
        };
        if size.contains(&0) {
            return Ok(SceneFrame {
                submissions: Vec::new(),
                stats,
            });
        }
        if !self.context.adapter.same_device(&renderer.context.adapter)
            || !settings.max_error_pixels.is_finite()
            || settings.max_error_pixels < 0.
        {
            return Err(invalid("invalid scene device or pixel error"));
        }
        let (camera, light) = view.matrices(size)?;
        let mut shadow = lighting
            .shadow
            .map(|map| map.projection(light, size))
            .transpose()?;
        let budget = settings.surface_budget.unwrap_or(u64::MAX);
        let bytes = |shadows| {
            let post = u64::from(size[0]) * u64::from(size[1]);
            renderer
                .post
                .attachment_bytes(renderer.post.mode(), post)
                .and_then(|aa| aa.checked_add(renderer.post.mode().lookup_bytes()))
                .and_then(|aa| attachment_bytes(size, shadows).ok()?.checked_add(aa))
                .ok_or_else(|| invalid("view attachment byte count overflow"))
        };
        stats.surface_bytes = bytes(shadow.is_some())?;
        if stats.surface_bytes > budget && shadow.is_some() && settings.allow_shadow_fallback {
            lighting.shadow = None;
            shadow = None;
            stats.surface_bytes = bytes(false)?;
        }
        if stats.surface_bytes > budget {
            return Err(invalid("view exceeds active surface budget"));
        }
        stats.shadows = shadow.is_some();
        let mut draws = Vec::with_capacity(self.entries.len());
        for (
            &motion_id,
            &SceneInstance {
                geometry,
                model,
                material,
            },
        ) in &self.entries
        {
            let Some(mesh) =
                geometry.select(model, camera, shadow, size, settings.max_error_pixels)
            else {
                stats.culled += 1;
                continue;
            };
            stats.simplified += usize::from(!std::ptr::eq(mesh, geometry.original));
            stats.triangles += u64::from(mesh.count / 3);
            draws.push(LitInstance {
                motion_id,
                mesh,
                model,
                material,
            });
        }
        let submissions = renderer.render_lit(target, size, view, &draws, lighting)?;
        Ok(SceneFrame { submissions, stats })
    }
}

/// Active attachment storage for a lit view. Includes backend-specific
/// intermediate textures, using the same accounting as `RenderSettings`.
/// # Errors
/// Returns an error when the byte count cannot fit in a `u64`.
pub fn attachment_bytes([w, h]: [u32; 2], shadows: bool) -> Result<u64, NativeError> {
    // D32, base, normal/material, camera depth, RGBA16F, optional shadow
    // and a private color attachment where host targets cannot attach.
    let bytes = 4 + 3 * 4 + 8 + u64::from(shadows) * 4 + u64::from(!cfg!(feature = "metal")) * 4;
    (u64::from(w) * u64::from(h))
        .checked_mul(bytes)
        .ok_or_else(|| invalid("attachment byte count overflow"))
}
