//! Stable host IDs and per-view selection. A scene borrows shared immutable
//! assets and owns instance state. Each renderer owns its own view storage.
use super::{
    Instance, LodChain, Mat4, NativeContext, NativeError, NativeSubmission, NativeTexture,
    Renderer3D, View, invalid,
};
use std::collections::BTreeMap;

#[derive(Clone, Copy)]
pub struct SceneInstance<'a> {
    pub geometry: &'a LodChain<'a>,
    pub model: Mat4,
    pub albedo: &'a NativeTexture,
    pub tint: [f32; 4],
}

#[derive(Clone, Copy, Debug, Default)]
pub struct RenderSettings {
    /// Bound on projected position error. Zero keeps the original mesh.
    pub max_error_pixels: f32,
    /// Logical attachment bytes for this view. Excludes external resources,
    /// allocation padding, retired frames and driver-private allocations.
    pub surface_budget: Option<u64>,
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
    /// Camera pages submitted in the overlap band or selected for a shared LOD cut.
    pub virtual_pages: usize,
    /// Meshlets offered to the GPU before frustum and depth rejection.
    pub meshlets: usize,
    /// Indexed arguments per virtual camera pass, including zero-count draws.
    pub meshlet_commands: usize,
    /// Static BLAS and CLAS held by continuous LOD pages, separate from `resident_bytes`.
    pub lod_acceleration_bytes: u64,
    /// New page uploads, including compact shared-LOD vertices and indices.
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
    /// Unique native ray-tracing clusters, excluding repeated instances.
    pub ray_clusters: u64,
    pub surface_bytes: u64,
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
    pub(super) entries: BTreeMap<u64, SceneInstance<'a>>,
    revision: u64,
    journal: std::cell::OnceCell<(std::rc::Rc<()>, std::collections::VecDeque<u64>)>,
}
impl<'a> Scene3D<'a> {
    #[must_use]
    pub fn new(context: &NativeContext) -> Self {
        Self {
            context: context.clone(),
            entries: BTreeMap::new(),
            revision: 0,
            journal: std::cell::OnceCell::new(),
        }
    }

    /// Insert or replace an instance. Failed changes leave the old value intact.
    /// # Errors
    /// Rejects foreign assets, invalid materials and singular transforms.
    pub fn set(&mut self, id: u64, instance: SceneInstance<'a>) -> Result<(), NativeError> {
        let device = &self.context.adapter;
        if instance.geometry.original.extended
            || !device.same_device(&instance.geometry.original.context.adapter)
            || !device.same_device(&instance.albedo.context.adapter)
            || !instance.tint.iter().all(|v| (0.0..=1.0).contains(v))
            || !instance.model.is_finite()
            || !instance.model.inverse().is_finite()
        {
            return Err(invalid("invalid scene asset or instance transform"));
        }
        self.entries.insert(id, instance);
        self.dirty(id);
        Ok(())
    }

    pub fn remove(&mut self, id: u64) -> bool {
        let removed = self.entries.remove(&id).is_some();
        if removed {
            self.dirty(id);
        }
        removed
    }
    // Readers have independent cursors. A slow reader simply rescans on overflow.
    fn dirty(&mut self, id: u64) {
        self.revision = self.revision.wrapping_add(1);
        if let Some((_, log)) = self.journal.get_mut() {
            // A scene-sized burst should not force every reader to revisit
            // all instances. Grow only on demand, bounded to 2 MiB of IDs.
            // Do not truncate history just because a batch removed entries.
            let window = (self.entries.len() / 8).clamp(4096, 262_144);
            if log.len() >= window {
                log.pop_front();
            }
            log.push_back(id);
        }
    }
    pub(super) fn journal(&self) -> &(std::rc::Rc<()>, std::collections::VecDeque<u64>) {
        self.journal.get_or_init(Default::default)
    }
    #[must_use]
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// Draw the visible meshes using their textures and vertex tint.
    /// # Errors
    /// Rejects mismatched devices, invalid quality settings, insufficient
    /// budget and any underlying recording or submission error.
    pub fn render(
        &self,
        renderer: &mut Renderer3D,
        target: &NativeTexture,
        size: [u32; 2],
        view: View,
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
        let camera = view.matrices(size)?;
        let budget = settings.surface_budget.unwrap_or(u64::MAX);
        stats.surface_bytes = attachment_bytes(size)?;
        if stats.surface_bytes > budget {
            return Err(invalid("view exceeds active surface budget"));
        }
        let mut draws = Vec::with_capacity(self.entries.len());
        for &SceneInstance {
            geometry,
            model,
            albedo,
            tint,
        } in self.entries.values()
        {
            let Some(mesh) = geometry.select(model, camera, size, settings.max_error_pixels) else {
                stats.culled += 1;
                continue;
            };
            stats.simplified += usize::from(!std::ptr::eq(mesh, geometry.original));
            stats.triangles += u64::from(mesh.count / 3);
            draws.push(Instance {
                mesh,
                model,
                albedo,
                tint,
            });
        }
        let submissions = renderer
            .forward(target, size, view, &draws, 1)?
            .into_iter()
            .collect();
        Ok(SceneFrame { submissions, stats })
    }
}

/// Depth and private color attachment for the basic view.
/// # Errors
/// Returns an error when the byte count cannot fit in a `u64`.
pub fn attachment_bytes([w, h]: [u32; 2]) -> Result<u64, NativeError> {
    let bytes = 4 + u64::from(!cfg!(feature = "metal")) * 4;
    (u64::from(w) * u64::from(h))
        .checked_mul(bytes)
        .ok_or_else(|| invalid("attachment byte count overflow"))
}
