//! Independent high-sample estimator. Reuse the sampling implementation,
//! without temporal lighting caches or a denoiser in reference mode.
pub(super) mod frame_cache;
mod nee_at;
pub(super) mod nrc;
#[cfg(feature = "dx12")]
mod sealed_receiver;
mod window;
pub(in crate::native::scene3d) use window::ReferenceWindow;

use super::super::{Domain, Sampler, Sequence, Sequences, resident};
use super::{GpuLights, GpuVisibility, Layout, QueryView, Result, SamplingDevice, invalid};
use crate::native::runtime::{adapter::Adapter, compute::PrivateScratch};
use crate::{NativeShaderBatch, NativeSubmission, NativeTexture, ShaderPipeline};

pub(super) fn vertex_sample_keys(seed: u32, bounce: u32) -> [u32; 4] {
    use super::super::sequence::address_key;
    [
        Domain::LightChoice,
        Domain::LightSurface,
        Domain::ScatterChoice,
        Domain::ScatterDirection,
    ]
    .map(|domain| address_key(seed, domain, bounce, 0))
}

// Keep the fields used by the untextured standard path in five float4 loads.
// The evaluated material still uses the normal metallic-roughness or
// specular-glossiness workflow. Match the layout in evaluate.hlsli.
const fn pack_path_material(material: &[[u32; 4]; 12], profile: u32) -> [[u32; 4]; 5] {
    let [metallic, roughness, cutoff, flags] = material[1];
    let [_, _, transmission, thickness] = material[8];
    [
        material[0],
        [metallic, roughness, flags, material[3][2]],
        material[2],
        material[4],
        [transmission, thickness, profile, cutoff],
    ]
}

#[test]
fn compact_path_material_preserves_shading_factors() {
    let material =
        std::array::from_fn(|row| std::array::from_fn(|channel| (4 * row + channel) as u32));
    assert_eq!(
        pack_path_material(&material, 123),
        [
            [0, 1, 2, 3],
            [4, 5, 7, 14],
            [8, 9, 10, 11],
            [16, 17, 18, 19],
            [34, 35, 123, 6],
        ]
    );
}

#[derive(Clone, Copy, Debug)]
pub struct ReferenceSettings {
    /// Per pixel. Larger renders are split into ordered GPU batches.
    pub samples: u32,
    /// Secondary interactions after the camera hit, up to 32.
    pub max_bounces: u32,
    pub seed: u32,
    pub exterior_ior: f32,
}
impl Default for ReferenceSettings {
    fn default() -> Self {
        Self {
            samples: 256,
            max_bounces: 6,
            seed: 42,
            exterior_ior: 1.,
        }
    }
}

#[expect(
    clippy::struct_excessive_bools,
    reason = "Independent policy switches, mirrored by the kernel key."
)]
pub struct GpuReferenceTracer {
    pub(super) chunks: Option<Vec<NativeSubmission>>,
    /// Preferred entry for fused Local dispatches.
    pub path_entry: super::PathEntry,
    // The separate RR camera pipeline is available through GpuTransport.
    pub(super) queued_entry: super::PathEntry,
    reset: Option<ShaderPipeline>,
    frame_grid: Option<frame_cache::Grid>,
    pub(super) layers_requested: bool,
    pub(super) layers: Option<NativeTexture>,
    pub(super) nrc_requested: bool,
    nrc: nrc::State,
    pub(super) nee_feedback: bool,
    feedback: Option<nee_at::History>,
    prepass: Option<ShaderPipeline>,
    first_guided: Option<FirstGuided>,
    seed_pass: Option<ShaderPipeline>,
    local_resume: Option<LocalResume>,
    photons: Option<super::photons::Photons>,
    pub(super) photon_radius: f32,
    pub(super) vertex_merging: bool,
    pub(super) subpixel: bool,
    pub(super) roulette_scale: Option<f32>,
    pub(super) thin_glass_direct_lighting: bool,
    pub(super) tuning: super::PathTuning,
    pub(super) lighting_quarters: u32,
    pub(super) sampling: super::PathSampling,
    pub(super) adaptive_target_error: f32,
    device: SamplingDevice,
    size: [u32; 2],
    kernel: Option<(Layout, Features, ShaderPipeline)>,
    translation_only: Option<(std::rc::Weak<()>, bool)>,
    pub(super) split: bool,
    pub(super) rtxpt: bool,
    pub(super) rtxpt_atlas: Option<NativeTexture>,
    pub(super) guiding: bool,
    allocator: Option<ShaderPipeline>,
    pub(super) adaptive: Option<super::allocation::History>,
    field: Option<super::guiding::World>,
    pub(super) joint_mis: bool,
    pub(super) caustics: u32,
    guides: Option<Vec<NativeTexture>>,
    predecessor: Option<(std::rc::Weak<()>, u64)>,
    pub(super) images: Vec<NativeTexture>,
    published: Option<usize>,
}

pub(super) fn is_translation_only(model: glam::Mat4) -> bool {
    model.x_axis == glam::Vec4::X
        && model.y_axis == glam::Vec4::Y
        && model.z_axis == glam::Vec4::Z
        && model.w_axis.is_finite()
        && model.w_axis.w == 1.0
}

#[cfg(test)]
#[test]
fn translation_only_requires_identity_linear_transform() {
    use glam::{Mat4, Vec3};

    assert!(is_translation_only(Mat4::IDENTITY));
    assert!(is_translation_only(Mat4::from_translation(Vec3::new(
        1.0, -2.0, 0.5
    ))));
    assert!(!is_translation_only(Mat4::from_rotation_y(0.25)));
    assert!(!is_translation_only(Mat4::from_scale(Vec3::new(
        -1.0, 1.0, 1.0
    ))));
    assert!(!is_translation_only(Mat4::from_scale(Vec3::new(
        1.0, 0.75, 1.0
    ))));
    assert!(!is_translation_only(Mat4::from_translation(Vec3::splat(
        f32::NAN
    ))));
}
// Reusing one low-dimensional Sobol construction at every path decision
// correlates emitter choice, BSDF and roulette. Keep it for film coverage
// and use separately addressed pseudo-random dimensions for transport.
pub(super) const ROUTES: Sequences =
    Sequences::uniform(Sequence::Pcg).with(Domain::Camera, Sequence::OwenSobol);

use super::transport_kernel::{
    Features, GuideDraw, LOCAL_SIDE, LightSelection, MaskSampling, Pass, Signals, kernel,
    local_grid,
};

// These two programs share the regular Local queue and scratch storage.
// Only the first stratum follows the receiver selected by the RR guides.
struct FirstGuided {
    integrate: ShaderPipeline,
    resume: ShaderPipeline,
}

struct LocalResume {
    pipeline: ShaderPipeline,
    storage: PrivateScratch,
    rows: u32,
}

impl LocalResume {
    fn new(adapter: &Adapter, size: [u32; 2], layout: Layout, features: Features) -> Result<Self> {
        let cols = local_grid(size)[0];
        let row_bytes = cols
            .checked_mul(LOCAL_SIDE.pow(2))
            .and_then(|n| n.checked_mul(features.local_stride(layout)))
            .ok_or_else(|| invalid("local path row exceeds 32-bit addressing"))?;
        let allocate = |height| {
            let bytes = row_bytes
                .checked_mul(height)
                .ok_or_else(|| invalid("local path state exceeds 32-bit addressing"))?;
            PrivateScratch::new(adapter, bytes as usize).map_err(crate::NativeError::Recording)
        };
        // Query once per kernel variant. Keep the original band if the driver
        // cannot provide a budget, dispatch a larger grid or reserve its storage.
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        if features.hit_resume
            && features.local_rows < local_grid(size)[1]
            && let Some(memory) = adapter.memory_usage()
        {
            let free = memory.budget_bytes.saturating_sub(memory.used_bytes);
            let capacity = (free / 8).min(u64::from(adapter.limits().storage_buffer_bytes));
            let height = merged_band_rows(
                local_grid(size)[1],
                features.local_rows,
                capacity as u32 / row_bytes,
            );
            let wide = Features {
                local_rows: height,
                ..features
            };
            if height > features.local_rows
                && adapter.supports_local_ray_generation(wide.local_size(size))
                && let Ok(storage) = allocate(height)
            {
                return Ok(Self {
                    pipeline: kernel(size, layout, wide, Pass::LocalResume)?,
                    storage,
                    rows: height,
                });
            }
        }
        Ok(Self {
            pipeline: kernel(size, layout, features, Pass::LocalResume)?,
            storage: allocate(features.local_rows)?,
            rows: features.local_rows,
        })
    }
}

#[cfg(any(feature = "dx12", feature = "vulkan"))]
fn merged_band_rows(rows: u32, original: u32, capacity: u32) -> u32 {
    // Reserve only enough rows to reduce the number of producer/consumer pairs.
    let batches = rows.div_ceil(capacity.max(original));
    if batches < rows.div_ceil(original) {
        rows.div_ceil(batches)
    } else {
        original
    }
}

#[cfg(all(test, any(feature = "dx12", feature = "vulkan")))]
#[test]
fn hit_execution_merges_only_when_a_dispatch_can_be_saved() {
    assert_eq!(merged_band_rows(27, 9, 0), 9);
    assert_eq!(merged_band_rows(27, 9, 13), 9);
    assert_eq!(merged_band_rows(27, 9, 14), 14);
    assert_eq!(merged_band_rows(27, 9, 26), 14);
    assert_eq!(merged_band_rows(27, 9, 27), 27);
    assert_eq!(merged_band_rows(1, 1, u32::MAX), 1);
    for rows in 1..80_u32 {
        for capacity in 1..=rows {
            let original = rows.min(9);
            let height = merged_band_rows(rows, original, capacity);
            assert!((original..=capacity.max(original)).contains(&height));
            assert_eq!(rows.div_ceil(height), rows.div_ceil(capacity.max(original)));
            if height > original {
                assert!(rows.div_ceil(height) < rows.div_ceil(height - 1));
            }
        }
    }
}

impl GpuReferenceTracer {
    /// # Errors
    /// Allocation of the scene-linear accumulation image failed.
    pub fn new(primary: &GpuVisibility) -> Result<Self> {
        let (device, size) = primary.extent();
        Self::with_extent(device, size)
    }

    fn with_extent(device: &SamplingDevice, size: [u32; 2]) -> Result<Self> {
        Ok(Self {
            sampling: super::PathSampling::Independent,
            adaptive_target_error: super::GpuTransport::DEFAULT_ADAPTIVE_TARGET_ERROR,
            chunks: None,
            path_entry: super::PathEntry::default(),
            queued_entry: super::PathEntry::RayGeneration,
            reset: None,
            frame_grid: None,
            layers_requested: false,
            layers: None,
            nrc_requested: false,
            nrc: nrc::State::default(),
            nee_feedback: false,
            feedback: None,
            prepass: None,
            first_guided: None,
            seed_pass: None,
            local_resume: None,
            photons: None,
            photon_radius: 0.,
            vertex_merging: false,
            subpixel: false,
            roulette_scale: None,
            thin_glass_direct_lighting: true,
            tuning: super::PathTuning::default(),
            lighting_quarters: 4,
            device: device.clone(),
            size,
            kernel: None,
            translation_only: None,
            split: false,
            allocator: None,
            adaptive: None,
            field: None,
            guiding: false,
            rtxpt: false,
            rtxpt_atlas: None,
            joint_mis: true,
            caustics: 1,
            guides: None,
            predecessor: None,
            images: vec![resident::texture(device, size)?],
            published: None,
        })
    }

    /// Scene-linear RGB. Alpha is the fraction of valid samples. Reject any
    /// frame with alpha below one when constructing numerical references.
    #[must_use]
    pub fn output(&self) -> Option<&NativeTexture> {
        let i = self.published?;
        Some(
            self.nrc
                .current()
                .map_or(&self.images[i], |network| &network.output),
        )
    }

    pub(super) const fn nrc_active(&self) -> bool {
        self.published.is_some() && self.nrc.current().is_some()
    }

    /// Entry of the last published integration, regardless of pending preferences.
    #[must_use]
    pub fn active_entry(&self) -> Option<super::PathEntry> {
        self.published?;
        Some(self.kernel.as_ref()?.1.entry)
    }

    pub(super) fn apply_tuning(&mut self, tuning: super::PathTuning) {
        // No prior proposals or radiance estimates can leak across an edit.
        self.tuning = tuning;
        self.feedback = None;
        self.frame_grid = None;
    }

    pub(super) fn nee_at_history_index(&self) -> Option<u32> {
        self.published?;
        self.feedback.as_ref()?.index()
    }

    pub(super) fn accumulation_bytes(&self) -> u64 {
        self.images
            .iter()
            .chain(self.guides.iter().flatten())
            .chain(self.rtxpt_atlas.iter())
            .chain(self.layers.iter())
            .map(|image| u64::from(image.size().0) * u64::from(image.size().1) * 16)
            .sum::<u64>()
            + self.frame_grid.as_ref().map_or(0, frame_cache::Grid::bytes)
            + self.nrc.current().map_or(0, nrc::Network::bytes)
            + self.feedback.as_ref().map_or(0, nee_at::History::bytes)
    }

    pub(super) fn guides(&self) -> Option<&NativeTexture> {
        let guides = self.guides.as_ref()?;
        let index = self.published?;
        guides.get(if guides.len() == 1 { 0 } else { index })
    }

    /// Jitter primary rays using the visibility camera and trace all paths
    /// on the GPU. Waiting on the returned submission covers all chunks.
    /// # Errors
    /// Invalid depth, sample count, camera or scene bindings, or GPU failure.
    pub fn render(
        &mut self,
        scene: &QueryView,
        primary: &GpuVisibility,
        lights: &GpuLights,
        options: ReferenceSettings,
    ) -> Result<NativeSubmission> {
        self.integrate(
            scene,
            primary,
            lights,
            super::transport::Inputs {
                settings: super::TransportSettings {
                    mode: super::TransportMode::Reference,
                    rays: options,
                    ..Default::default()
                },
                frame_seeds: None,
            },
            None,
        )
    }
    pub(super) fn integrate(
        &mut self,
        scene: &QueryView,
        primary: &GpuVisibility,
        lights: &GpuLights,
        input: super::transport::Inputs,
        window: Option<window::WindowInput<'_>>,
    ) -> Result<NativeSubmission> {
        if let Some(chunks) = &mut self.chunks {
            chunks.clear();
        }
        let options = input.settings.rays;
        let sampling = if input.settings.mode == super::TransportMode::Reference {
            super::PathSampling::Independent
        } else if self.sampling == super::PathSampling::Adaptive {
            if !self.adaptive_target_error.is_finite() || self.adaptive_target_error < 0. {
                return Err(invalid("invalid adaptive target error"));
            }
            // Preserve both strata at low budgets. Bypass all allocation
            // resources when no pixel can safely return a path.
            if options.samples <= 2 || self.adaptive_target_error == 0. {
                super::PathSampling::Stratified
            } else {
                self.sampling
            }
        } else {
            self.sampling
        };
        // A compact adaptive tail shares its submission with allocation.
        // Larger offline batches carry sums across bounded submissions.
        // No second indirect hit can survive a shallower path. Otherwise
        // compaction is independent of the owner of primary visibility.
        let local = options.max_bounces >= 2;
        let compact = sampling == super::PathSampling::Adaptive
            && (4..=32).contains(&options.samples)
            && !self.vertex_merging;
        let limit = if sampling == super::PathSampling::Adaptive && !compact {
            options
                .samples
                .saturating_add((options.samples / 2).min((options.samples / 4).max(1)))
        } else {
            options.samples
        };
        let (device, film_size) = primary.extent();
        let size = self.size;
        let context = &self.device.context;
        if !primary.matches_scene(scene)
            || (window.is_none() && size != film_size)
            || !device.context.shares_device(context)
            || !lights.base.device.context.shares_device(context)
            || options.max_bounces > 32
            || !(1.0..=100.).contains(&options.exterior_ior)
        {
            return Err(invalid("invalid reference settings or visibility"));
        }
        let sampler = Sampler::new(options.seed, ROUTES, options.samples)
            .map_err(|e| invalid(&e.to_string()))?;
        // A progressive film owns an unjittered camera, but borrows the exact
        // resident material table (including texture pages) of the live frame.
        let palette = window.map_or(primary, |w| w.live).palette()?;
        let mut layout = scene.descriptors();
        layout.pages = palette.pages_count();

        let inline_path = primary.source == super::PrimarySource::InlinePath;
        let guided_output = self.split || self.rtxpt;
        let local_lighting = inline_path;
        let film_single = local_lighting
            && guided_output
            && !self.guiding
            && local
            && self.caustics == 1
            && sampling != super::PathSampling::Adaptive;
        let filtered_local = guided_output && film_single && options.samples == 1;
        if !matches!(self.caustics, 1 | 2 | 4) {
            return Err(invalid("caustic branches must be 1, 2 or 4"));
        }
        if compact && self.reset.is_none() {
            self.reset = Some(super::paths::reset_queue()?);
        }
        let blue = sampling == super::PathSampling::BlueNoise;
        if !self.photon_radius.is_finite() || self.photon_radius < 0. {
            return Err(invalid("photon radius must be finite and nonnegative"));
        }
        if self.vertex_merging && (self.caustics != 1 || self.photon_radius <= 0.) {
            return Err(invalid(
                "vertex merging needs a positive radius and independent, uncached paths",
            ));
        }
        let photons = self.photon_radius > 0. && options.max_bounces > 0;
        let adaptive = sampling == super::PathSampling::Adaptive && options.samples > 1;
        let preparation = if self.nee_feedback {
            super::mesh_light::LightPreparation::Feedback
        } else {
            super::mesh_light::LightPreparation::Standard
        };
        let set = lights.resolve_material(scene, Some(palette), preparation)?;
        let mut lamps = [0u32; 2];
        if local_lighting && lights.base.active <= 64 {
            for (i, lamp) in lights
                .source
                .iter()
                .filter(|l| l.emission != [0.; 3])
                .enumerate()
            {
                if !matches!(lamp.kind, super::LightKind::Rectangle { .. }) {
                    lamps[i / 32] |= 1 << (i % 32);
                }
            }
        }
        let count_lamps = lamps[0].count_ones() + lamps[1].count_ones();
        let single_path = options.samples == 1
            && self.caustics == 1
            && !guided_output
            && !self.guiding
            && !photons
            && palette.standard
            && layout.pages == 0;
        #[cfg(feature = "vulkan")]
        let standalone = single_path && context.adapter.supports_shader_objects();
        #[cfg(not(feature = "vulkan"))]
        let standalone = false;
        let specialize = local || standalone;
        let local_path =
            local && input.settings.mode == super::TransportMode::Path && !self.guiding && !photons;
        // An open boundary never owns a medium stack. Counting it as a
        // single volume would switch the entire camera and lighting route
        // whenever the last two open surfaces become one, or vice versa.
        let open_only = local_path && palette.has_solids && !palette.has_closed_volumes;
        let single_solid = specialize
            && !open_only
            && palette.has_solids
            && scene
                .keys
                .iter()
                .filter(|k| palette.solid_rows.get(k.material).copied().unwrap_or(true))
                .take(2)
                .count()
                == 1;
        let rough_base = local && palette.standard && palette.rough_base && !palette.has_solids;
        // After the last scatter the only possible radiance is a sky miss.
        // A separately bound, incomplete palette must still report bad rows.
        // At 1 SPP the guides and first indirect distance are already known
        // by the time a filtered Local path reaches its terminal segment.
        // Thin glass can change direction or produce a delta event, but
        // it cannot emit light at the end of the path. For the separate
        // camera pass the punctual mask is empty, so check all emitters
        // directly. Keep the general BSDF and the ray's MIS weight.
        let mapped_path = local
            && !local_lighting
            && input.settings.mode == super::TransportMode::Path
            && options.samples == 1
            && sampling == super::PathSampling::Stratified
            && self.caustics == 1
            && !self.guiding
            && !photons
            && input.frame_seeds.is_none()
            && palette.standard
            && !palette.has_solids
            && palette.linear_repeat
            && lights.distant_only(&set);
        let terminal_visibility = palette.dark_emission
            && scene.material_count <= palette.solid_rows.len()
            && set.mesh_ranges.is_empty()
            && (mapped_path
                || (rough_base
                    && local_lighting
                    && (!guided_output || filtered_local)
                    && count_lamps == lights.base.active));
        // A single directional lamp plus the sky has at most one bit in
        // the exact-light mask. Keep both the indexed emitter lookup and
        // the stochastic two-sided proposal for translucent receivers.
        let distant = local_lighting
            && (guided_output || terminal_visibility)
            && count_lamps > 0
            && lights.distant_only(&set);
        let single_sun = terminal_visibility
            && !scene.extended
            && distant
            && count_lamps == 1
            && set.active == 2
            && lights.extra.environment.is_some();
        let linear_repeat = terminal_visibility && palette.linear_repeat;
        let linear_maps = local_path && palette.linear_maps;
        let distant_maps = linear_maps && lights.distant_only(&set);
        let concentrated_sky = lights
            .extra
            .environment
            .as_ref()
            .is_some_and(|sky| sky.cosine_mix == 0.);
        let use_nrc = self
            .nrc
            .prepare(
                self.nrc_requested
                    && local_path
                    && options.samples == 1
                    && self.caustics == 1
                    && !self.split
                    && self.lighting_quarters == 4
                    && sampling == super::PathSampling::Stratified
                    && input.frame_seeds.is_none(),
                device,
                size,
                scene,
                false,
                None,
            )
            .is_some();
        let probe = window.is_some_and(|w| w.probe);
        if probe {
            // A dedicated 1x1 tracer owns the entire record. Header and
            // up to 34 events including terminal visibility.
            if self.layers.is_none() {
                self.layers = Some(resident::texture(device, [7, 35])?);
            }
        } else if self.layers_requested {
            if input.settings.mode != super::TransportMode::Path
                || self.caustics != 1
                || self.guiding
                || photons
                || input.frame_seeds.is_some()
                || use_nrc
                || self.lighting_quarters != 4
                || sampling != super::PathSampling::Stratified
            {
                return Err(invalid(
                    "light layers require full-rate stratified Path without caches or branching",
                ));
            }
            let cols = if options.samples == 1 { 2 } else { 3 };
            let extent = [size[0] * cols, size[1] * 3];
            if self
                .layers
                .as_ref()
                .is_none_or(|t| t.size() != (extent[0], extent[1]))
            {
                self.layers = Some(resident::texture(device, extent)?);
            }
        }
        let mut features = Features {
            tuning: self.tuning.variant(
                self.roulette_scale.is_some() && options.max_bounces >= 2,
                self.nee_feedback && set.active > 1,
                input.frame_seeds.is_some_and(|s| s.kind.orca()),
            ),
            point_program: palette.program.as_ref().map(|p| p.source),
            reference_window: window.is_some(),
            layers: self.layers_requested || probe,
            reference_probe: probe,
            nrc: use_nrc,
            surface_hits: primary.layout == super::PrimaryLayout::Surface,
            inline_path,
            frame_cache: input.frame_seeds.map(|s| s.grid(size)),
            nee_feedback: self.nee_feedback && set.active > 1,
            sky_patches: set.sky_patches,
            flat_sky: local_path
                && lights
                    .extra
                    .environment
                    .as_ref()
                    .is_some_and(|s| s.extent == [1, 1, 0, 0]),
            // Fixed-level paths can omit the cone from their continuation.
            // Fixed-level paths use the incoming segment for light reuse.
            nee_segment_footprint: (palette.standard && layout.pages == 0)
                || palette.linear_repeat
                || palette.linear_maps,
            tile_record: false,
            // Each dispatch covers exactly one sample, with no adaptive tail
            // or caustic branches. Both Local kernels use the same index.
            film_single,
            filtered_path: false,
            standalone,
            fused: false,
            entry: super::PathEntry::Compute,
            reorder_resume: false,
            hit_resume: false,
            fixed_level_queue: false,
            // A pose can change the normal offset even with a 32-byte stride.
            vertex_fetch: if single_sun
                && local
                && scene.vertex_fetch == super::VertexFetch::Mixed32
                && context.backend() == crate::NativeBackend::Dx12
            {
                scene.vertex_fetch
            } else {
                super::VertexFetch::General
            },
            // The producer and resume pass must agree on the permutation.
            progressive: options.samples > 1
                && matches!(
                    sampling,
                    super::PathSampling::Stratified | super::PathSampling::Adaptive
                ),
            // Thin sheets can transmit without owning a volume. Check
            // the entire palette, including secondary-only surfaces.
            opaque: standalone && !palette.has_transmission && !palette.has_solids,
            thin_direct: (input.settings.mode == super::TransportMode::Reference
                || self.thin_glass_direct_lighting)
                && palette.has_thin_glass
                && set.keys.analytic > 0,
            // Thin diffuse sheets can require two-sided light sampling even
            // when no surface in the palette supports glossy transmission.
            diffuse_only_transmission: local_lighting
                && (guided_output || single_sun)
                && palette.standard
                && palette.base_map_only
                && !palette.has_glass
                && !palette.has_solids,
            local_rows: 0,
            guide_draw: GuideDraw::Standard,
            local_single: local
                && options.samples == 1
                && (!guided_output
                    || (local_path && palette.core_maps && self.rtxpt && !self.split && !adaptive))
                && self.caustics == 1,
            distant: distant_maps || (distant && (guided_output || single_sun)),
            single_sun,
            adaptive,
            compact,
            photons,
            vcm: photons && self.vertex_merging,
            blue,
            guided: self.guiding,
            rtxpt: self.rtxpt,
            sparse_lighting: self.lighting_quarters < 4,
            prepare_guides: false,
            stratify_glass: self.rtxpt
                && input.settings.mode == super::TransportMode::Path
                // An index-matched fog boundary has no Fresnel choices.
                && (palette.no_scattering
                    || palette.has_refractive_interface
                    || options.exterior_ior != 1.)
                && !self.guiding
                && !self.split
                && !photons
                && self.caustics == 1,
            signals: if self.split {
                Signals::Split
            } else {
                Signals::Color
            },
            volume: palette.has_solids,
            open_only,
            single_solid,
            glass_profile: false,
            albedo_profile: false,
            compact_path_materials: false,
            translation_only_geometry: false,
            raw_vertex_keys: false,
            sealed_receiver_faces: 0,
            standard: (specialize && palette.standard) || (linear_maps && palette.standard_linear),
            base_map_only: layout.pages > 0 && palette.base_map_only,
            linear_maps,
            point_maps: local_path && palette.point_maps,
            point_color: local_path && palette.point_color,
            point_dielectric: false,
            directional_analytics: false,
            core_maps: local_path && palette.core_maps,
            core_repeat: local_path && palette.core_repeat,
            simple_lobes: local_path && palette.core_maps && palette.simple_lobes,
            no_scattering: local_path && palette.core_maps && palette.no_scattering,
            scattering_guides: self.rtxpt && palette.has_solids && !palette.no_scattering,
            punctual_volume_spots: !palette.no_scattering && lights.has_punctual_spots(),
            linear_repeat,
            linear_page: false,
            rough_base,
            white_specular: false,
            terminal_visibility,
            masks: MaskSampling::for_scene(scene, local, linear_repeat),
            roulette: self.roulette_scale.is_some() && options.max_bounces >= 2,
            // Include mesh emitters and the environment, even outside the camera frustum.
            lights: if !specialize || set.active > 1 {
                LightSelection::NeeAt
            } else if set.active == 1 && lights.extra.environment.is_some() {
                LightSelection::SkyOnly
            } else {
                LightSelection::AtMostOne
            },
            // A sky with zero cosine weight can use the same draw as any leaf.
            cdf_tree: (single_path || guided_output)
                && !set.sky_patches
                && local_lighting
                && local
                && set.active > 1
                && concentrated_sky,
            // The same point lamp can acquire or lose a profile between
            // submissions without changing the light count or its kind.
            ies_profiles: !lights.profiles.is_empty(),
            area_only: distant_maps
                || specialize
                    && lights.profiles.is_empty()
                    && (lights.base.active == 0
                        || (guided_output && count_lamps == lights.base.active)),
            mesh_lights_only: local_path
                && set.keys.analytic == 0
                && lights.extra.environment.is_none()
                && !set.keys.meshes.is_empty(),
        };
        let local_cutout =
            local && features.local_cone() && features.masks == MaskSampling::SingleCutout;
        if local {
            features.plan_filtered_path(layout, input.settings, sampling, self.caustics);
            // The separate-camera Path kernel has no clustered lamp list.
            // mapped_path checked all emitters, including those off screen.
            features.distant |= mapped_path && terminal_visibility && features.filtered_path;
            features.linear_page = context.backend() == crate::NativeBackend::Dx12
                && local_cutout
                && features.linear_repeat
                && palette.prepare_linear_page(scene)?;
            features.plan_local_queue(
                context.backend(),
                layout,
                local_grid(size),
                context.adapter.limits().storage_buffer_bytes,
            )?;
        }
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        if let Some(grid) = features.fused_grid(context.backend(), size) {
            features.fused = true;
            features.entry = self
                .path_entry
                .resolve(|| context.adapter.supports_local_ray_generation(grid));
        }
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        if input.settings.mode == super::TransportMode::Path
            && features.can_keep_raw_paths(context.backend(), layout, palette.no_scattering)
            && self.queued_entry == super::PathEntry::RayGeneration
            && context
                .adapter
                .supports_local_ray_generation(size.map(|n| n.div_ceil(8) * 8))
        {
            features.local_rows = 0;
            features.entry = super::PathEntry::RayGeneration;
            features.raw_vertex_keys = context.backend() == crate::NativeBackend::Dx12
                && sampling == super::PathSampling::Stratified;
        }
        // Each Local dispatch owns a single sample. Separate the lighting
        // of the guide owner from later draws, even in a multi-sample film.
        features.plan_camera_guides(scene.keys.len(), options.samples, sampling, self.caustics);
        features.progressive |= (local_cutout || features.prepare_guides)
            && (features.local_single || features.fused)
            && sampling == super::PathSampling::Stratified;
        features.raw_vertex_keys &= !features.progressive;
        // Large light sets can exceed the 64-light analytic mask. Only
        // intersectable rectangle lamps need the explicit segment loop.
        if features.prepare_guides && !features.area_only {
            features.area_only = lights.source.iter().all(|light| {
                light.emission == [0.; 3]
                    || !matches!(light.kind, super::LightKind::Rectangle { .. })
            });
        }
        // Fixed-level atlas paths may still contain glass and textured
        // emitters. Keep their sampling, but exclude unsupported lobes
        // only when the entire active palette proves them absent.
        let dx12 = context.backend() == crate::NativeBackend::Dx12;
        if features.point_color
            && features.standard
            && features.prepare_guides
            && features.local_single
            && features.open_only
            && features.simple_lobes
        {
            features.point_dielectric = palette.point_dielectric;
            features.directional_analytics = lights.directional_analytics();
        }
        features.white_specular = palette.white_specular
            && ((local_cutout && (dx12 || features.fused))
                || (dx12 && features.prepare_guides && features.simple_lobes));
        if primary.source.traces_camera() && guided_output {
            return Err(invalid(
                "inline camera does not support reconstruction guides",
            ));
        }
        features.tile_record = features.can_pack_tile(context.backend(), scene.keys.len());
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        if features.prepare_guides {
            // Both queue passes use complete tiles, even on partial edges.
            features.entry = self.queued_entry.resolve(|| {
                context
                    .adapter
                    .supports_local_ray_generation(features.local_size(size))
            });
            features.reorder_resume = features.entry == super::PathEntry::RayGeneration
                && context.adapter.supports_ray_reordering();
            features.hit_resume =
                features.can_queue_rays(layout) && context.adapter.supports_hit_execution();
            // The camera pass and both lighting passes read the same geometry.
            // Classify every bound mesh, including off-camera reflectors.
            if features.hit_resume && scene.stream_slots == 0 {
                features.vertex_fetch = scene.vertex_fetch;
            }
        }
        let raw_energy = dx12
            && features.entry == super::PathEntry::RayGeneration
            && !features.uses_local_queue()
            && !features.fused
            && !features.prepare_guides
            && !features.rtxpt
            && !features.layers
            && !features.adaptive
            && !features.photons
            && features.frame_cache.is_none()
            && features.standard
            && !features.thin_direct
            && layout.pages == 0
            && !layout.opacity;
        features.compact_path_materials = raw_energy;
        if raw_energy && scene.motion.is_none() && scene.stream_slots == 0 {
            // Include off-camera instances. Continuation and shadow rays can
            // reach geometry that is absent from the camera's first hits.
            let identity = std::rc::Rc::downgrade(&scene.identity);
            if let Some((_, eligible)) = self
                .translation_only
                .as_ref()
                .filter(|(previous, _)| previous.ptr_eq(&identity))
            {
                features.translation_only_geometry = *eligible;
            } else {
                let eligible = scene.keys.iter().all(|key| is_translation_only(key.model));
                self.translation_only = Some((identity, eligible));
                features.translation_only_geometry = eligible;
            }
        }
        let albedo_profiles = if raw_energy {
            palette.path_albedo_profiles()
        } else {
            None
        };
        features.albedo_profile = albedo_profiles.is_some();
        let glass_profile = if raw_energy
            && features.single_solid
            && !palette.has_dispersion
            && options.exterior_ior == 1.
        {
            // single_solid counted the only active thickness-bearing mesh.
            // Other materials cannot set the medium IOR or use this LUT.
            scene.keys.iter().find_map(|key| {
                if !palette
                    .solid_rows
                    .get(key.material)
                    .copied()
                    .unwrap_or(false)
                {
                    return None;
                }
                let row = palette
                    .path_constants()
                    .as_chunks::<12>()
                    .0
                    .get(key.material)?;
                let roughness = f32::from_bits(row[1][1]);
                let ior = f32::from_bits(row[3][2]);
                (f32::from_bits(row[8][2]) > 0.
                    && roughness.is_finite()
                    && roughness > 0.
                    && ior.is_finite()
                    && ior > 1.)
                    .then_some((roughness, ior))
            })
        } else {
            None
        };
        features.glass_profile = glass_profile.is_some();
        #[cfg(feature = "dx12")]
        let sealed_receiver = if features.translation_only_geometry
            && features.single_solid
            && !palette.has_dispersion
            && !layout.clustered
            && !layout.grouped
            && !layout.nee_exclusions
            && !layout.software
            && lights.extra.environment.is_none()
        {
            sealed_receiver::prepare(scene, palette, &set, layout)
        } else {
            None
        };
        #[cfg(feature = "dx12")]
        if let Some(receiver) = &sealed_receiver {
            features.sealed_receiver_faces = receiver.faces();
        }
        // Only external consumers of separated lighting need this atlas.
        let guide_height = if self.split {
            size[1]
                .checked_mul(6)
                .ok_or_else(|| invalid("guide extent"))?
        } else {
            0
        };
        let guide_count = if features.film_single { 1 } else { 2 };
        if guide_height == 0 {
            self.guides = None;
        } else if self
            .guides
            .as_ref()
            .is_none_or(|g| g.len() != guide_count || g[0].size().1 != guide_height)
        {
            let extent = [size[0], guide_height];
            self.guides = Some(
                std::iter::repeat_with(|| resident::texture(device, extent))
                    .take(guide_count)
                    .collect::<Result<Vec<_>>>()?,
            );
        }
        if self
            .kernel
            .as_ref()
            .is_none_or(|(l, f, _)| *f != features || !l.supports(layout))
        {
            let resume = features
                .uses_local_queue()
                .then(|| LocalResume::new(&scene.map.adapter, size, layout, features))
                .transpose()?;
            let mut dispatch = features;
            if let Some(queue) = &resume {
                dispatch.local_rows = queue.rows;
            }
            let step = kernel(size, layout, dispatch, Pass::Integrate)?;
            let prepass = features
                .prepare_guides
                .then(|| kernel(size, layout, features, Pass::CameraGuides))
                .transpose()?;
            let first_guided = if features.guide_draw == GuideDraw::Standard {
                None
            } else {
                let first = Features {
                    guide_draw: GuideDraw::First,
                    ..dispatch
                };
                Some(FirstGuided {
                    integrate: kernel(size, layout, first, Pass::Integrate)?,
                    resume: kernel(size, layout, first, Pass::LocalResume)?,
                })
            };
            let seed_pass = features
                .frame_cache
                .map(|grid| kernel(grid.extent, layout, features, Pass::FrameSeed))
                .transpose()?;

            let emission = if photons {
                Some(super::photons::Photons::new(
                    device,
                    size,
                    kernel(size, layout, features, Pass::Emit)?,
                    self.vertex_merging,
                )?)
            } else {
                None
            };
            self.allocator = adaptive
                .then(|| kernel(size, layout, features, Pass::Allocate))
                .transpose()?;
            self.local_resume = resume;
            self.prepass = prepass;
            self.first_guided = first_guided;
            self.seed_pass = seed_pass;
            self.photons = emission;
            self.kernel = Some((layout, features, step));
        }
        let step = &self
            .kernel
            .as_ref()
            .ok_or_else(|| invalid("missing reference shader"))?
            .2;
        let [reverse, mask] = primary.camera_flags()?;
        let frame = if window.is_none() && input.settings.mode == super::TransportMode::Reference {
            0
        } else {
            input.settings.frame
        };
        let mut raw = vec![[0u32; 4]; 23];
        self.tuning.write_constants(features.tuning, &mut raw);
        raw[4][0] = u32::from(self.subpixel);
        if let Some(window) = window {
            let [x, y] = window.origin;
            // Camera-only reference has no reprojection. Reuse the first
            // previous-projection row for global pixel addresses.
            raw[13] = [x, y, film_size[0], film_size[1]];
        }
        if features.rtxpt {
            // Use the same reversed projection for the guide and for NGX.
            let vp = primary
                .snapshot()
                .ok_or_else(|| invalid("missing RTXPT projection"))?
                .0;
            let depth = if reverse != 0 {
                vp.row(2)
            } else {
                vp.row(3) - vp.row(2)
            };
            raw.resize(24, [0; 4]);
            raw.push(depth.to_array().map(f32::to_bits));
        }
        if let Some(program) = &palette.program {
            // Immediately after the last optional film row. A fixed address
            // avoids a second, dependent fetch on every material evaluation.
            raw.resize(25, [0; 4]);
            raw.extend(program.parameters().map(|row| row.map(f32::to_bits)));
            let rows = program.table.borrow();
            raw.push([rows.len() as u32, 0, 0, 0]);
            raw.extend_from_slice(&rows);
        }
        if features.rtxpt && features.hit_resume && features.progressive {
            // Share frame shifts and domain keys. Each draw still applies
            // its own progressive index and per-pixel scramble.
            use super::super::sequence::pascal;
            raw.push([pascal(frame.reverse_bits()), 0, 0, 0]);
            raw.extend(
                (0..=options.max_bounces).map(|bounce| vertex_sample_keys(sampler.seed, bounce)),
            );
        }
        let mut cache_stamp = None;
        if let Some(seeds) = input.frame_seeds {
            let grid = frame_cache::Grid::prepare(
                &mut self.frame_grid,
                &scene.map.adapter,
                seeds,
                features.orca_reconstruction(),
                self.tuning.sharc,
            )?;
            // NEE-AT owns row 18.xy. Adaptive sampling and cache seeds
            // are mutually exclusive, so share row 22.xy instead.
            debug_assert!(!adaptive);
            raw[22][..2].copy_from_slice(&[seeds.count, seeds.rows]);
            raw[18][2..].copy_from_slice(&[grid.slots(), seeds.scale.to_bits()]);
            if seeds.kind.sharc() {
                cache_stamp = Some(frame_cache::Stamp::new(
                    nee_at::Stamp::capture(primary, input.settings, self.roulette_scale)?,
                    primary.ray_origin()?,
                    &set,
                    &scene.identity,
                ));
            }
        } else {
            self.frame_grid = None;
        }
        // Uniform for the whole view. Changing the threshold does not
        // require a new shader permutation or an additional binding.
        raw[17][2] = self.roulette_scale.unwrap_or_default().to_bits();
        // The two layouts are mutually exclusive. Keep the three sparse
        // rates uniform so switching between them reuses the same pipeline.
        raw[17][3] = if features.sparse_lighting {
            debug_assert!(features.rtxpt && !features.photons && !features.vcm);
            self.lighting_quarters
        } else {
            self.photon_radius.to_bits()
        };
        raw[17][0] = u32::from(self.joint_mis);
        if let Some(sky) = &lights.extra.environment {
            raw[22][2] = sky.cosine_mix.to_bits();
        }
        if self.guiding {
            if self.field.is_none() {
                self.field = Some(super::guiding::World::new(primary)?);
            }
            raw[17][1] = u32::from(
                self.field
                    .as_ref()
                    .is_some_and(|f| f.frames.valid(primary, &set)),
            );
        } else {
            self.field = None;
        }
        if adaptive {
            raw[22][1] = self.adaptive_target_error.to_bits();
            if self.adaptive.is_none() {
                self.adaptive = Some(super::allocation::History::new(primary)?);
            }
            raw[22][0] = u32::from(
                self.adaptive
                    .as_ref()
                    .is_some_and(|h| h.moments.valid(primary, &set)),
            );
        } else {
            self.adaptive = None;
        }
        let mut pose = None;
        if self.rtxpt {
            // A single current-frame atlas. Temporal storage belongs to RR.
            if self.rtxpt_atlas.is_none() {
                self.rtxpt_atlas = Some(resident::texture(device, [size[0], size[1] * 4])?);
            }
        } else {
            self.rtxpt_atlas = None;
        }
        let feedback_stamp = if features.nee_feedback {
            let s = nee_at::Stamp::capture(primary, input.settings, self.roulette_scale)?;
            let continuous =
                nee_at::History::prepare(&mut self.feedback, &scene.map.adapter, size, &set, &s)?;
            raw[18][0] = u32::from(continuous);
            raw[18][1] = u32::from(palette.has_glass && options.max_bounces >= 2);
            Some(s)
        } else {
            self.feedback = None;
            None
        };
        let surface_motion = feedback_stamp.is_some();
        if self.rtxpt || surface_motion {
            if let Some((camera, snapshot)) = primary.prior_view()
                && (!self.rtxpt
                    || self.predecessor.as_ref().is_some_and(|(s, i)| {
                        s.ptr_eq(&std::rc::Rc::downgrade(&primary.stream))
                            && i.wrapping_add(1) == primary.serial
                    }))
            {
                pose = snapshot.map(|s| &s.texture);
                // Pose-only updates leave every rigid mesh in world space.
                // The optical pass can use the hit point directly for those.
                let motion = match pose {
                    None => 0,
                    Some(_) if scene.placements_held() => 2,
                    Some(_) => 1,
                };
                raw[12] = [1, motion, raw.len() as u32, 0];
                for (i, row) in camera
                    .view_projection
                    .transpose()
                    .to_cols_array_2d()
                    .iter()
                    .enumerate()
                {
                    raw[13 + i] = row.map(f32::to_bits);
                }
                if let Some(previous) = snapshot {
                    scene.pose_ranges(Some(previous), &[], |range| raw.push(range))?;
                }
            }
            if surface_motion && raw[12][0] == 0 {
                // A changing mesh without a retained pose cannot supply
                // an inverse correspondence, even if frame IDs match.
                raw[18][0] = 0;
                let vp = primary
                    .snapshot()
                    .ok_or_else(|| invalid("missing current projection"))?
                    .0;
                for (i, row) in vp.transpose().to_cols_array_2d().iter().enumerate() {
                    raw[13 + i] = row.map(f32::to_bits);
                }
            }
        }
        self.predecessor = None;
        raw[0] = [
            u32::from(lights.extra.environment.is_some()),
            reverse,
            mask,
            Domain::Camera as u32,
        ];
        raw[1][0] = options.exterior_ior.to_bits();
        raw[2] = primary.ray_origin()?.map(f32::to_bits);
        raw[6] = primary.cone()?;
        raw[7..12].copy_from_slice(&primary.ray_frame()?);
        raw[1][1] = raw.len() as u32;
        if let Some(profiles) = albedo_profiles {
            raw.extend_from_slice(&profiles.values);
        } else {
            raw.extend_from_slice(super::energy::table());
        }
        if palette.has_solids {
            raw[12][3] = raw.len() as u32;
            if let Some((roughness, ior)) = glass_profile {
                raw.extend_from_slice(&super::energy::glass_profile(roughness, ior));
            } else {
                raw.extend_from_slice(super::energy::glass());
            }
        }
        let one_raygen = features.entry == super::PathEntry::RayGeneration
            && !features.uses_local_queue()
            && !features.fused;
        if features.raw_vertex_keys {
            use super::super::sequence::pascal;
            raw[22][0] = raw.len() as u32;
            raw[22][1] = pascal(frame.reverse_bits());
            // The terminal hit still runs the vertex prologue before it
            // checks the bounce budget and accumulates emission.
            raw.extend(
                (0..=options.max_bounces + 1)
                    .map(|bounce| vertex_sample_keys(sampler.seed, bounce)),
            );
        }
        if one_raygen && let Some(index) = set.inline_mesh_hit_index() {
            raw[1][2..].copy_from_slice(&index);
        } else {
            raw[1][2] = raw.len() as u32;
            raw[1][3] = set.mesh_pages;
            raw.extend_from_slice(&set.mesh_ranges);
        }
        if one_raygen && layout.pages == 0 && features.standard {
            raw[5][2] = raw.len() as u32;
            if features.compact_path_materials {
                let base = raw[1][1];
                for (index, material) in palette
                    .path_constants()
                    .as_chunks::<12>()
                    .0
                    .iter()
                    .enumerate()
                {
                    let profile = albedo_profiles
                        .map_or(material[11][0], |profiles| base + profiles.offsets[index]);
                    raw.extend_from_slice(&pack_path_material(material, profile));
                }
            } else {
                raw.extend_from_slice(palette.path_constants());
            }
        }
        raw[3][0] = Domain::User as u32;
        raw[3][1] = raw.len() as u32;
        for (i, lamp) in lights
            .source
            .iter()
            .filter(|x| x.emission != [0.; 3])
            .enumerate()
        {
            if matches!(lamp.kind, super::LightKind::Rectangle { .. }) {
                raw.push([i as u32, 0, 0, 0]);
            }
        }
        raw[3][2] = raw.len() as u32 - raw[3][1];
        lights.append_profiles(&mut raw);
        #[cfg(feature = "dx12")]
        if let Some(receiver) = &sealed_receiver {
            receiver.append(&mut raw);
        }
        let mut cfg = lights.lighting_params(size);
        // The backward containment ray is meaningful only for closed volumes.
        raw[4][2] = u32::from(palette.has_closed_volumes);
        // The first receiver may be skipped only if the open segment and
        // its endpoint have no independent emission. This includes unmapped
        // materials. The shader separately checks the actual scattering event.
        raw[4][1] = u32::from(
            palette.dark_emission
                && !palette.has_glass
                && !palette.has_solids
                && scene.material_count <= palette.solid_rows.len()
                && set.mesh_ranges.is_empty()
                && raw[3][2] == 0,
        );
        cfg[0] = [size[0], size[1], set.active, frame];
        cfg[1] = [sampler.seed, sampler.bits, ROUTES.packed(), 0];
        // Row 5.xy belongs to the IES directory, even when it is empty.
        raw[3][3] = features.local_stride(layout);
        raw[5][3] = self.caustics - 1;
        cfg[3] = [
            Domain::ScatterChoice as u32,
            Domain::ScatterDirection as u32,
            0,
            0,
        ];
        cfg[4] = [
            Domain::LightChoice as u32,
            Domain::LightSurface as u32,
            255,
            set.table_capacity(),
        ];
        self.published = None;
        // One sample per pixel owns the local slot. Accumulate in sample
        // order between passes, never allocate one queue per SPP.
        let paths_per_step = if local { 1 } else { 4 };
        if limit > paths_per_step {
            if self.images.len() == 1 {
                self.images.push(resident::texture(device, size)?);
            }
        } else {
            self.images.truncate(1);
        }
        let mut first = 0;
        let mut slot = 0;
        loop {
            let mut b = NativeShaderBatch::new(context);
            let layers = self
                .layers
                .as_ref()
                .map(|image| {
                    if first == 0 {
                        b.overwrite_texture(image)
                    } else {
                        b.import_texture(image)
                    }
                })
                .transpose()?;
            let nrc_records = self
                .nrc
                .current()
                .map(|n| b.overwrite_texture(&n.records))
                .transpose()?;
            let emitters = b.import_texture(&set.data)?;
            let sky = if let Some(env) = &lights.extra.environment {
                b.import_texture(env.distribution(false)?)?
            } else {
                emitters
            };
            // Keep the shared binding layout, but don't allocate and dispatch
            // a distribution builder when both MIS directions use unit mass.
            let distribution = if features.lights == LightSelection::NeeAt {
                b.import_texture(set.light_table()?)?
            } else {
                emitters
            };
            let shared = [
                emitters,
                distribution,
                sky,
                b.buffer(bytemuck::cast_slice(&raw).to_vec())?,
            ];
            let mut geometry = if features.masks.packed() {
                let taps = scene
                    .opacity
                    .taps()
                    .ok_or_else(|| invalid("missing packed opacity"))?;
                scene.bind_masks(&mut b, std::slice::from_ref(taps))?
            } else {
                scene.bind(&mut b)?
            };
            if features.linear_page {
                palette.append_linear(&mut b, &mut geometry)?;
            } else {
                palette.append(&mut b, &mut geometry)?;
            }
            let mask = if blue {
                Some(b.import_texture(device.blue_noise()?)?)
            } else {
                None
            };
            let hits = if primary.layout == super::PrimaryLayout::Camera
                || primary.source.traces_camera()
            {
                // RTXPT gets motion from the actual guide hit and prior pose.
                // Split signals, guiding and allocation still sample primary_hits.
                // Keep an initialized binding for variants that do not read it.
                if (window.is_none() && input.settings.mode != super::TransportMode::Path)
                    || self.split
                    || self.guiding
                    || adaptive
                {
                    return Err(invalid(
                        "primary visibility required for transport features",
                    ));
                }
                sky
            } else {
                b.import_texture(primary.hits())?
            };
            // Bound command memory while preserving the sample sum between
            // dispatches. The first pass does not depend on uninitialized data.
            let mut prev = if first == 0 {
                sky
            } else {
                b.import_texture(&self.images[1 - slot])?
            };
            let mut images = [prev; 2];
            images[slot] = b.overwrite_texture(&self.images[slot])?;
            if first == 0 && self.images.len() > 1 {
                images[1 - slot] = b.overwrite_texture(&self.images[1 - slot])?;
            }
            let mut aux = [sky; 2];
            if let Some(guides) = &self.guides {
                for (j, guide) in guides.iter().enumerate() {
                    aux[j] = if first == 0 || (!features.film_single && j == slot) {
                        b.overwrite_texture(guide)?
                    } else {
                        b.import_texture(guide)?
                    };
                }
            }
            let optics = if let Some(atlas) = &self.rtxpt_atlas {
                let previous_pose = if let Some(t) = pose {
                    b.import_texture(t)?
                } else {
                    sky
                };
                let target = if first == 0 {
                    b.overwrite_texture(atlas)?
                } else {
                    b.import_texture(atlas)?
                };
                Some([previous_pose, target])
            } else {
                None
            };
            let field = self
                .field
                .as_ref()
                .map(|f| f.bind(&mut b, first == 0, raw[17][1] != 0, frame, sky, hits))
                .transpose()?;
            let tail = if compact {
                let reset = self
                    .reset
                    .as_ref()
                    .ok_or_else(|| invalid("missing tail reset"))?;
                Some(super::allocation::tail(
                    &mut b,
                    reset,
                    size,
                    features.signals,
                )?)
            } else {
                None
            };
            let moments = if let (Some(h), Some(allocate)) = (&self.adaptive, &self.allocator) {
                let f = &h.moments;
                // Allocation reads the previous moments and writes a complete
                // plan. Transport consumes that plan and can now overwrite
                // the same moments handle, just like the previous pilot.
                let [history, plan] = &f.samples;
                let reuse = first == 0 && raw[22][0] != 0;
                let moments = if reuse {
                    b.import_texture(history)?
                } else {
                    b.overwrite_texture(history)?
                };
                let cost = h.pilot(&mut b, first == 0 && !reuse)?;
                let allocation = if first == 0 {
                    cfg[5] = [0, options.max_bounces, options.samples, sampling as u32];
                    let next = b.overwrite_texture(plan)?;
                    let mut inputs = vec![b.buffer(bytemuck::bytes_of(&cfg).to_vec())?];
                    inputs.extend(shared);
                    inputs.extend([sky, hits]);
                    if reuse {
                        inputs.extend([moments, b.import_texture(&f.hits)?]);
                    } else {
                        inputs.extend([sky, hits]);
                    }
                    inputs.push(cost);
                    inputs.extend(tail.into_iter().flatten());
                    inputs.extend_from_slice(&geometry);
                    inputs.push(next);
                    b.record(allocate, &inputs)?;
                    next
                } else {
                    b.import_texture(plan)?
                };
                Some([allocation, moments, cost])
            } else {
                None
            };
            let local_state = self
                .local_resume
                .as_ref()
                .map(|queue| {
                    queue
                        .storage
                        .bind(&mut b.batch)
                        .map(crate::NativeShaderResource)
                        .map_err(crate::NativeError::Recording)
                })
                .transpose()?;
            // All SPP dispatches read the same immutable proposal. The last
            // ordered sample owns the per-pixel feedback record. Publish once.
            let feedback = if let Some(history) = &self.feedback {
                let (banks, config) =
                    history.bind(&mut b, [emitters, distribution], frame, &raw)?;
                Some((history, banks, config))
            } else {
                None
            };
            let mut photon_inputs = None;
            for _ in 0..if local && compact {
                // The allocator and its indirect tail share one submission.
                limit
            } else {
                16
            } {
                let count = (limit - first).min(paths_per_step);
                cfg[3][2..].fill(0);
                cfg[1][3] = first;
                cfg[5] = [count, options.max_bounces, options.samples, sampling as u32];
                let mut args = vec![b.buffer(bytemuck::bytes_of(&cfg).to_vec())?];
                args.extend(shared);
                args.push(prev);
                args.push(hits);
                args.extend(mask);
                if let Some(map) = &self.photons {
                    // VCM seeds its map from the first sample in a dense
                    // four-sample batch. Preserve those exact map boundaries.
                    if photon_inputs.is_none() || (self.vertex_merging && first.is_multiple_of(4)) {
                        photon_inputs = Some(map.prepare(
                            &mut b,
                            bytemuck::bytes_of(&cfg),
                            &args,
                            &geometry,
                        )?);
                    }
                    if let Some(inputs) = photon_inputs {
                        args.extend(inputs);
                    }
                }
                let signal_slot = args.len();
                if features.film_single {
                    if guide_height != 0 {
                        args.push(aux[0]);
                    }
                } else if self.split {
                    args.extend([if first == 0 { sky } else { aux[1 - slot] }, aux[slot]]);
                }
                let pose_slot = args.len();
                if let Some(inputs) = optics {
                    args.extend(inputs);
                }
                if surface_motion && optics.is_none() {
                    args.push(if let Some(t) = pose {
                        b.import_texture(t)?
                    } else {
                        sky
                    });
                }
                if let Some(inputs) = field {
                    args.extend(inputs);
                }
                args.extend(moments.into_iter().flatten());
                if let Some([list, _]) = tail {
                    args.push(list);
                }
                let cache = if let Some(grid) = &self.frame_grid {
                    let buffer = grid.bind(&mut b, cache_stamp.as_ref())?;
                    args.push(buffer);
                    Some((grid, buffer))
                } else {
                    None
                };
                if let Some((_, banks, _)) = feedback {
                    args.extend(banks);
                }
                let mut queue_at = args.len();
                args.extend_from_slice(&geometry);
                args.push(images[slot]);
                let initial = self.first_guided.as_ref().filter(|_| first == 0);
                let step = initial.map_or(step, |draw| &draw.integrate);
                // Always refresh the hit, medium stack and NEE-AT list at
                // this stratum's film position. SHaRC only reads these slots.
                if let Some(prepass) = &self.prepass {
                    b.record(prepass, &args)?;
                }
                if let Some(texture) = layers {
                    args.insert(queue_at, texture);
                    queue_at += 1;
                }
                if let Some(records) = nrc_records {
                    args.insert(queue_at, records);
                    queue_at += 1;
                }
                if let Some(seed) = &self.seed_pass {
                    // Only a prepared primary is an image input to SHaRC.
                    let inputs = if cache_stamp.is_some() && self.prepass.is_none() {
                        &args[..args.len() - 1]
                    } else {
                        &args[..]
                    };
                    if cache_stamp.is_some() && (optics.is_some() || signal_slot != pose_slot) {
                        // Omit both kinds of guide output. A previous pose
                        // may still be needed by NEE-AT with or without RR.
                        let mut update = Vec::with_capacity(inputs.len());
                        update.extend_from_slice(&inputs[..signal_slot]);
                        if let Some([previous_pose, _]) = optics {
                            if surface_motion {
                                update.push(previous_pose);
                            }
                            update.extend_from_slice(&inputs[pose_slot + 2..]);
                        } else {
                            update.extend_from_slice(&inputs[pose_slot..]);
                        }
                        b.record(seed, &update)?;
                    } else {
                        b.record(seed, inputs)?;
                    }
                }
                if let Some((grid, buffer)) = cache {
                    grid.resolve(&mut b, buffer, cache_stamp.as_ref())?;
                }
                if let Some(resume) = &self.local_resume {
                    let [cols, rows] = local_grid(size);
                    let count = cols
                        .checked_mul(rows)
                        .ok_or_else(|| invalid("local tile count"))?;
                    let state = local_state.ok_or_else(|| invalid("missing Local path storage"))?;
                    // Only counts need clearing. Every reserved record is
                    // initialized before the suffix can consume it.
                    let counts = b.buffer(vec![0; count as usize * 4])?;
                    args.splice(queue_at..queue_at, [state, counts]);
                    for row in (0..rows).step_by(resume.rows as usize) {
                        // gates.zw address the current band and its first counter.
                        // Keep pixel coordinates and sample domains global.
                        if row != 0 {
                            cfg[3][2] = row * LOCAL_SIDE;
                            cfg[3][3] = row * cols;
                            args[0] = b.buffer(bytemuck::bytes_of(&cfg).to_vec())?;
                        }
                        b.record(step, &args)?;
                        let tail = initial.map_or(&resume.pipeline, |draw| &draw.resume);
                        b.record(tail, &args)?;
                    }
                } else {
                    b.record(step, &args)?;
                }
                if first + count == limit
                    && let Some((history, banks, config)) = feedback
                {
                    history.finish(&mut b, banks[1], config)?;
                }
                // The indirect tail consumes unnormalized sums from the dense prefix.
                if first + count == limit
                    && let Some([_, launch]) = tail
                {
                    cfg[3][2..].fill(0);
                    cfg[5][0] |= 1 << 31;
                    args[0] = b.buffer(bytemuck::bytes_of(&cfg).to_vec())?;
                    b.record(step, &args)?;
                    b.batch
                        .indirect(launch.0, 0)
                        .map_err(crate::NativeError::Recording)?;
                }
                prev = images[slot];
                slot = 1 - slot;
                first += count;
                if first == limit {
                    break;
                }
            }
            if let (Some(network), Some(records)) = (self.nrc.current(), nrc_records) {
                network.record(&mut b, records, images[1 - slot], frame)?;
            }
            let last = b.submit()?;
            if let Some(network) = self.nrc.current() {
                network.end()?;
            }
            if first == limit {
                if let Some(grid) = &mut self.frame_grid {
                    grid.publish(cache_stamp);
                }
                if let (Some(history), Some(s)) = (&mut self.feedback, feedback_stamp) {
                    history.publish(s, raw[18][0] != 0);
                }
                if self.rtxpt_atlas.is_some() {
                    self.predecessor =
                        Some((std::rc::Rc::downgrade(&primary.stream), primary.serial));
                }
                if let Some(h) = &mut self.adaptive {
                    h.moments.publish(Some(primary), &set);
                }
                if let Some(f) = &mut self.field {
                    f.publish(primary, &set);
                }
                self.published = Some(1 - slot);
                return Ok(last);
            }
            if let Some(chunks) = &mut self.chunks {
                chunks.push(last);
            }
        }
    }
}
