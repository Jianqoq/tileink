//! Independent high-sample estimator. Reuse the sampling implementation,
//! without temporal lighting caches or a denoiser in reference mode.
mod frame_cache;
mod reservoir;

use super::super::{Domain, Sampler, Sequence, Sequences, resident};
use super::{GpuLights, GpuVisibility, Layout, QueryView, Result, SamplingDevice, invalid};
use crate::{NativeShaderBatch, NativeSubmission, NativeTexture, ShaderPipeline};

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
    /// Schedule for the next render. The default is Megakernel.
    pub schedule: super::PathSchedule,
    /// Preferred entry for compatible Local dispatches.
    pub path_entry: super::PathEntry,
    reset: Option<ShaderPipeline>,
    shadows: Option<ShaderPipeline>,
    frame_grid: Option<frame_cache::Grid>,
    pub(super) restir_pt: Option<super::RestirPtEnhanced>,
    reservoirs: Option<reservoir::History>,
    frame_seed: Option<ShaderPipeline>,
    local_resume: Option<(
        ShaderPipeline,
        crate::native::runtime::compute::PrivateScratch,
    )>,
    photons: Option<super::photons::Photons>,
    pub(super) photon_radius: f32,
    pub(super) vertex_merging: bool,
    pub(super) direct: Option<NativeTexture>,
    pub(super) deferred_direct: bool,
    pub(super) hybrid_film: Option<[f32; 2]>,
    pub(super) roulette_scale: Option<f32>,
    pub(super) indirect_denoise: [f32; 3],
    pub(super) indirect: Option<(NativeTexture, ShaderPipeline)>,
    pub(super) sampling: super::PathSampling,
    pub(super) adaptive_target_error: f32,
    device: SamplingDevice,
    size: [u32; 2],
    kernel: Option<(Layout, Features, ShaderPipeline)>,
    pub(super) split: bool,
    pub(super) optical: bool,
    pub(super) distance_guides: bool,
    pub(super) shared_guides: Option<[NativeTexture; 3]>,
    pub(super) separate_sunlight: bool,
    pub(super) guiding: bool,
    allocator: Option<ShaderPipeline>,
    pub(super) adaptive: Option<super::allocation::History>,
    field: Option<super::guiding::World>,
    pub(super) joint_mis: bool,
    pub(super) caustics: u32,
    guides: Option<Vec<NativeTexture>>,
    pub(super) secondary: Option<[NativeTexture; 2]>,
    predecessor: Option<(std::rc::Weak<()>, u64)>,
    pub(super) images: Vec<NativeTexture>,
    published: Option<usize>,
}
// Reusing one low-dimensional Sobol construction at every path decision
// correlates emitter choice, BSDF and roulette. Keep it for film coverage
// and use separately addressed pseudo-random dimensions for transport.
pub(super) const ROUTES: Sequences =
    Sequences::uniform(Sequence::Pcg).with(Domain::Camera, Sequence::OwenSobol);

use super::transport_kernel::{
    Features, LOCAL_SIDE, LightSelection, MaskSampling, Pass, Signals, kernel, local_grid,
};

impl GpuReferenceTracer {
    /// # Errors
    /// Allocation of the scene-linear accumulation image failed.
    pub fn new(primary: &GpuVisibility) -> Result<Self> {
        let (device, size) = primary.extent();
        Ok(Self {
            sampling: super::PathSampling::Independent,
            adaptive_target_error: super::GpuTransport::DEFAULT_ADAPTIVE_TARGET_ERROR,
            chunks: None,
            schedule: super::PathSchedule::default(),
            path_entry: super::PathEntry::default(),
            reset: None,
            shadows: None,
            frame_grid: None,
            restir_pt: None,
            reservoirs: None,
            frame_seed: None,
            local_resume: None,
            photons: None,
            photon_radius: 0.,
            vertex_merging: false,
            direct: None,
            deferred_direct: false,
            hybrid_film: None,
            roulette_scale: None,
            indirect_denoise: [0.; 3],
            indirect: None,
            device: device.clone(),
            size,
            kernel: None,
            split: false,
            allocator: None,
            adaptive: None,
            field: None,
            guiding: false,
            optical: false,
            distance_guides: false,
            shared_guides: None,
            separate_sunlight: false,
            joint_mis: true,
            caustics: 1,
            guides: None,
            secondary: None,
            predecessor: None,
            images: vec![resident::texture(device, size)?],
            published: None,
        })
    }

    /// Scene-linear RGB. Alpha is the fraction of valid samples. Reject any
    /// frame with alpha below one when constructing numerical references.
    #[must_use]
    pub fn output(&self) -> Option<&NativeTexture> {
        self.published.map(|i| &self.images[i])
    }
    pub(super) fn has_daylight(&self) -> bool {
        self.kernel.as_ref().is_some_and(|(_, f, _)| f.daylight)
    }

    /// Schedule of the published image, independent of pending setting changes.
    #[must_use]
    pub fn active_schedule(&self) -> Option<super::PathSchedule> {
        use super::PathSchedule;
        self.published?;
        let f = self.kernel.as_ref()?.1;
        Some(if f.uses_local_queue() {
            PathSchedule::Local
        } else if f.sorted {
            PathSchedule::Sorted
        } else if f.wave {
            PathSchedule::Wavefront
        } else {
            PathSchedule::Megakernel
        })
    }

    /// Entry of the last published integration, regardless of pending preferences.
    #[must_use]
    pub fn active_entry(&self) -> Option<super::PathEntry> {
        self.published?;
        Some(self.kernel.as_ref()?.1.fused_entry.unwrap_or_default())
    }

    pub(super) fn direct_filter(&self) -> Option<super::RayFilter> {
        self.published?;
        self.kernel.as_ref()?.1.filter
    }

    pub(super) fn restir_history_index(&self) -> Option<u32> {
        self.published?;
        self.reservoirs.as_ref()?.index()
    }

    pub(super) fn accumulation_bytes(&self) -> u64 {
        // During a transition the two optical history slots can have
        // different heights. The temporary NRD band can also be shorter
        // than the viewport. Count every resident RGBA32F texel once.
        self.images
            .iter()
            .chain(self.direct.iter())
            .chain(self.indirect.iter().map(|(image, _)| image))
            .chain(self.guides.iter().flatten())
            .chain(self.secondary.iter().flatten())
            .map(|image| u64::from(image.size().0) * u64::from(image.size().1) * 16)
            .sum::<u64>()
            + self.frame_grid.as_ref().map_or(0, frame_cache::Grid::bytes)
            + self
                .reservoirs
                .as_ref()
                .map_or(0, reservoir::History::bytes)
    }

    pub(super) fn guides(&self) -> Option<&NativeTexture> {
        // Band-local scratch is never a public split radiance image.
        if self.direct_filter().is_some() {
            return None;
        }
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
                raster: None,
                filter: None,
            },
        )
    }
    pub(super) fn integrate(
        &mut self,
        scene: &QueryView,
        primary: &GpuVisibility,
        lights: &GpuLights,
        input: super::transport::Inputs<'_>,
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
        let wave = matches!(
            self.schedule,
            super::PathSchedule::Wavefront | super::PathSchedule::Sorted
        );
        // No second indirect hit can survive a shallower path. Otherwise
        // compaction is independent of the owner of primary visibility.
        let local = self.schedule == super::PathSchedule::Local && options.max_bounces >= 2;
        let compact = sampling == super::PathSampling::Adaptive
            && !wave
            && (4..=32).contains(&options.samples)
            && !self.vertex_merging;
        let limit = if sampling == super::PathSampling::Adaptive && !compact {
            options
                .samples
                .saturating_add((options.samples / 2).min((options.samples / 4).max(1)))
        } else {
            options.samples
        };
        let (device, size) = primary.extent();
        let context = &self.device.context;
        if !primary.matches_scene(scene)
            || self.size != size
            || !device.context.shares_device(context)
            || !lights.base.device.context.shares_device(context)
            || options.max_bounces > 32
            || !(1.0..=100.).contains(&options.exterior_ior)
        {
            return Err(invalid("invalid reference settings or visibility"));
        }
        let sampler = Sampler::new(options.seed, ROUTES, options.samples)
            .map_err(|e| invalid(&e.to_string()))?;
        let palette = primary.palette()?;
        let mut layout = scene.descriptors();
        layout.pages = palette.pages_count();
        let film = self.hybrid_film;

        // Local produces each pixel exactly once per sample, either inline
        // or in its continuation. No invocation reads another pixel's sums.
        // Both producer types can postpone visibility until the sampled
        // light is known. Only Deferred can sum punctuals at a raster hit.
        let inline_path = primary.source == super::PrimarySource::InlinePath;
        let surface_path = primary.source == super::PrimarySource::SurfacePath;
        let local_lighting = self.deferred_direct || inline_path;
        let film_single = (film.is_some() && self.optical || local_lighting && self.split)
            && !self.guiding
            && local
            && self.caustics == 1
            && sampling != super::PathSampling::Adaptive;
        let filtered_local = self.split && film_single && film.is_none() && options.samples == 1;
        let distances = self.distance_guides && filtered_local && self.optical;
        let sorted = self.schedule == super::PathSchedule::Sorted;
        if !matches!(self.caustics, 1 | 2 | 4) {
            return Err(invalid("caustic branches must be 1, 2 or 4"));
        }
        let limit = if wave {
            limit
                .checked_mul(self.caustics)
                .ok_or_else(|| invalid("path count overflow"))?
        } else {
            limit
        };
        if (wave || compact) && self.reset.is_none() {
            self.reset = Some(super::paths::reset_queue()?);
        }
        let blue = sampling == super::PathSampling::BlueNoise;
        if !self.photon_radius.is_finite() || self.photon_radius < 0. {
            return Err(invalid("photon radius must be finite and nonnegative"));
        }
        if self.vertex_merging && (wave || self.caustics != 1 || self.photon_radius <= 0.) {
            return Err(invalid(
                "vertex merging needs a positive radius and independent, uncached Megakernel or Local paths",
            ));
        }
        let photons = self.photon_radius > 0. && options.max_bounces > 0;
        let adaptive = sampling == super::PathSampling::Adaptive && options.samples > 1;
        let set = lights.resolve(scene)?;
        let deferred = self.deferred_direct;
        // Deferred Hybrid handles the complete first surface in screen order.
        // General wavefront and adaptive queues cannot resume its lobe sums
        // or reuse another pixel's cluster mask.
        if deferred
            && (wave
                || compact
                || adaptive
                || (self.split && self.indirect_denoise != [0.; 3])
                || self.guiding
                || photons
                || (options.samples > 4
                    && !(self.split && self.schedule == super::PathSchedule::Local))
                || self.caustics != 1)
        {
            return Err(invalid("incompatible fused Hybrid configuration"));
        }
        let spatial = deferred && self.indirect_denoise != [0.; 3];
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
        // A mixed light set would trace both a punctual shadow and a sky
        // shadow for every film sample. Preserve one NEE draw per path.
        let exact = deferred && count_lamps != 0 && !(self.split && count_lamps < set.active);
        // Both Local passes use the same scene proofs as Deferred. They
        // determine which fields can be reconstructed from the committed
        // triangle and the immutable material table at the queue boundary.
        let single_path = options.samples == 1
            && self.caustics == 1
            && !spatial
            && !self.split
            && !wave
            && !self.guiding
            && !photons
            && palette.standard
            && layout.pages == 0;
        #[cfg(feature = "vulkan")]
        let standalone = single_path && context.adapter.supports_shader_objects();
        #[cfg(not(feature = "vulkan"))]
        let standalone = false;
        let specialize = deferred || local || standalone;
        let single_solid = specialize
            && palette.has_solids
            && scene
                .keys
                .iter()
                .filter(|k| palette.solid_rows.get(k.material).copied().unwrap_or(true))
                .take(2)
                .count()
                == 1;
        // Producer and resume must agree on where a dense path is cut.
        // The Vulkan single-volume shader can use the same cut as DX12.
        let dense_local = single_path
            && local
            && deferred
            && self.roulette_scale.is_none()
            && options.max_bounces >= 3
            && (context.backend() == crate::NativeBackend::Dx12 || (standalone && single_solid));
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
            && (input.frame_seeds.is_none() || surface_path)
            && palette.standard
            && !palette.has_solids
            && palette.linear_repeat
            && lights.distant_only(&set);
        let terminal_visibility = !spatial
            && palette.dark_emission
            && scene.material_count <= palette.solid_rows.len()
            && set.mesh_ranges.is_empty()
            && (mapped_path
                || (rough_base
                    && local_lighting
                    && (!self.split || filtered_local)
                    && count_lamps == lights.base.active));
        // A single directional lamp plus the sky has at most one bit in
        // the exact-light mask. Keep both the indexed emitter lookup and
        // the stochastic two-sided proposal for translucent receivers.
        let distant = local_lighting
            && (self.split || terminal_visibility)
            && count_lamps > 0
            && lights.distant_only(&set);
        let single_sun = terminal_visibility
            && !scene.extended
            && distant
            && count_lamps == 1
            && set.active == 2
            && lights.extra.environment.is_some();
        let linear_repeat = terminal_visibility && palette.linear_repeat;
        // An open boundary changes direction and IOR at the hit but never
        // owns a segment of participating media. Include secondary surfaces
        // in both proofs, even if the current camera cannot see them.
        let local_path = local
            && input.settings.mode == super::TransportMode::Path
            && self.restir_pt.is_none()
            && input.frame_seeds.is_none()
            && !self.guiding
            && !photons;
        let linear_maps = local_path && palette.linear_maps;
        let distant_maps = linear_maps && lights.distant_only(&set);
        let concentrated_sky = lights
            .extra
            .environment
            .as_ref()
            .is_some_and(|sky| sky.cosine_mix == 0.);
        let mut features = Features {
            surface_hits: primary.layout == super::PrimaryLayout::Surface,
            raster_ids: primary.raster_bits.is_some(),
            inline_path,
            frame_cache: input.frame_seeds.map(|s| s.grid(size)),
            restir_pt: self.restir_pt,
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            pt_shuffle: self.restir_pt.is_some_and(|pt| pt.max_history > 0)
                && context.adapter.supports_compute_shuffle(),
            #[cfg(not(any(feature = "dx12", feature = "vulkan")))]
            pt_shuffle: false,
            tile_record: false,
            filter: None,
            film: film.is_some(),
            // Each dispatch covers exactly one sample, with no adaptive tail
            // or caustic branches. Both Local kernels use the same index.
            film_single,
            filtered_path: false,
            standalone,
            fused_entry: None,
            dense_local,
            fixed_level_queue: false,
            // single_sun excludes extended binds. A uniform stride helps
            // DXIL here but regressed the measured SPIR-V lighting kernels.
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
            opaque: (standalone || dense_local) && !palette.has_transmission && !palette.has_solids,
            // Thin diffuse sheets can require two-sided light sampling even
            // when no surface in the palette supports glossy transmission.
            diffuse_only_transmission: local_lighting
                && (self.split || single_sun)
                && palette.standard
                && palette.base_map_only
                && !palette.has_glass
                && !palette.has_solids,
            local_rows: 0,
            local_single: local
                && options.samples == 1
                && !spatial
                && !self.split
                && self.caustics == 1,
            deferred,
            distant: distant_maps || (distant && (self.split || single_sun)),
            single_sun,
            punctual: exact,
            clustered: exact && count_lamps > 8,
            spatial,
            adaptive,
            compact,
            photons,
            vcm: photons && self.vertex_merging,
            blue,
            wave,
            sorted,
            guided: self.guiding,
            optical: self.optical,
            rr_glass: self.optical
                && palette.has_closed_volumes
                && palette.has_glass
                && matches!(
                    input.filter.map(|f| f.method),
                    Some(super::RayFilter::RayReconstruction(_))
                ),
            signals: if self.split && film.is_some() {
                Signals::Coverage
            } else if distances {
                Signals::Distances
            } else if self.split {
                Signals::Split
            } else {
                Signals::Color
            },
            volume: palette.has_solids,
            open_only: local_path && palette.has_solids && !palette.has_closed_volumes,
            single_solid,
            standard: (specialize && palette.standard) || (linear_maps && palette.standard_linear),
            base_map_only: layout.pages > 0 && palette.base_map_only,
            linear_maps,
            linear_repeat,
            linear_page: false,
            rough_base,
            white_specular: false,
            terminal_visibility,
            masks: MaskSampling::for_scene(scene, local, linear_repeat),
            roulette: self.roulette_scale.is_some() && options.max_bounces >= 2,
            // Resolution counts every emitting mesh triangle and the environment,
            // including emitters that are invisible to the raster camera.
            lights: if local_lighting
                && (self.split || single_sun)
                && set.active == 2
                && set.mesh_ranges.is_empty()
            {
                LightSelection::Pair
            } else if !specialize || set.active > 1 {
                LightSelection::Tree
            } else if set.active == 1 && lights.extra.environment.is_some() {
                LightSelection::SkyOnly
            } else {
                LightSelection::AtMostOne
            },
            // Keep the camera and all suffix domains independent. The inline
            // RR producer owns both MIS directions just like Deferred, even
            // when the second surface is resolved by the frame cache.
            daylight: false,
            stratified_sky: film_single
                && self.split
                && (deferred || (inline_path && distances))
                && concentrated_sky
                && sampling == super::PathSampling::Stratified,
            // A sky with zero cosine weight can use the same draw as any leaf.
            cdf_tree: (single_path || self.split)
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
                        || (self.split && count_lamps == lights.base.active)),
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
        // The filter owns the three FP16 targets. Only hit distances need scratch.
        let rr_surface = self
            .shared_guides
            .as_ref()
            // A separate glass preparation pass needs both virtual depth
            // and specular distance. The one-plane form has just one slot.
            .filter(|_| features.distance_suffix() && !features.rr_glass);
        let planes = if surface_path {
            // The full surface integrator owns the SDK targets directly.
            // Neither the public atlas nor continuation scratch is needed.
            features.signals = Signals::SharedDistances;
            0
        } else if rr_surface.is_some() {
            features.signals = Signals::SharedDistances;
            // The filter must opt in independently of shared G-buffer
            // targets. Other consumers retain the ordinary optical atlas.
            features.daylight = self.separate_sunlight
                && self.joint_mis
                && palette.has_transmission
                && features.can_split_daylight();
            1
        } else if distances {
            4
        } else if film.is_some() {
            7
        } else {
            6
        };
        // Select the entry after the filter has finalized its output layout.
        // Fusing Local never changes which guides the consumer requested.
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        {
            features.fused_entry = features
                .fused_grid(context.backend(), input.filter.map(|f| f.method), size)
                .map(|grid| {
                    self.path_entry
                        .resolve(|| context.adapter.supports_local_ray_generation(grid))
                });
        }
        // In these single-draw kernels every stratified domain uses
        // index zero of the per-pixel, per-bounce scrambled Owen net.
        features.progressive |= local_cutout
            && (features.local_single || features.fused_entry.is_some())
            && sampling == super::PathSampling::Stratified;
        // Scalar dielectric energy benefits DXIL and the fused SPIR-V
        // entry. Keep full RGB for tinted palettes and queued Vulkan paths.
        features.white_specular = local_cutout
            && palette.white_specular
            && (context.backend() == crate::NativeBackend::Dx12 || features.fused_entry.is_some());
        let filter = input.filter.filter(|f| {
            (context.backend() == crate::NativeBackend::Dx12
                || features.fused_entry.is_some()
                || self.restir_pt.is_some())
                && features.accepts_filter(f.method)
        });
        if primary.source.traces_camera() && self.split && filter.is_none() {
            return Err(invalid(
                "inline camera requires its matching reconstruction targets",
            ));
        }
        features.filter = filter.map(|f| f.method);
        if features.filter.is_some() && features.distant_path() {
            // Reevaluate the current environment on each submission. Switching
            // from a constant to a map must also switch both MIS directions.
            let sky = lights.extra.environment.as_ref().filter(|s| s.active);
            if features.can_project_sky(self.joint_mis, set.active, sky.map(|s| s.extent)) {
                features.lights = LightSelection::ProjectedSky;
            }
            features.vertex_fetch = scene.vertex_fetch;
            // Absence of glass still allows diffuse transmission on sheets.
            features.diffuse_only_transmission = !palette.has_glass;
        }
        features.tile_record =
            self.restir_pt.is_none() && features.can_pack_tile(context.backend(), scene.keys.len());
        // The fused launch was checked at 8x8 granularity. A queue can pad
        // a partial right or bottom tile to 40x40 and exceed the ray limit.
        #[cfg(feature = "vulkan")]
        if features.fused_entry == Some(super::PathEntry::RayGeneration)
            && features.uses_local_queue()
            && !context
                .adapter
                .supports_local_ray_generation(features.local_size(size))
        {
            features.fused_entry = Some(super::PathEntry::Compute);
        }
        // Direct RR and the single-dispatch NRD path need no separate
        // guide atlas. DX12 NRD only needs two FP32 distances until
        // the matching band has resumed, before the next band starts.
        let guide_height = if !self.split {
            0
        } else if filter.is_none() {
            size[1]
                .checked_mul(planes)
                .ok_or_else(|| invalid("guide extent"))?
        } else if !distances && features.uses_local_queue() {
            size[1].min(LOCAL_SIDE * features.local_rows)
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
            let step = kernel(size, layout, features, Pass::Integrate)?;
            let frame_seed = features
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
            self.shadows = sorted
                .then(|| kernel(size, layout, features, Pass::Shadow))
                .transpose()?;
            self.local_resume = if features.uses_local_queue() {
                let bytes = (local_grid(size)[0] * features.local_rows)
                    .checked_mul(LOCAL_SIDE.pow(2))
                    .and_then(|n| n.checked_mul(features.local_stride(layout)))
                    .ok_or_else(|| invalid("local path state exceeds 32-bit addressing"))?;
                // The renderer already serializes its submissions. A single, exact-sized
                // allocation can outlive every band and frame of this kernel variant.
                let scratch = crate::native::runtime::compute::PrivateScratch::new(
                    &scene.map.adapter,
                    bytes as usize,
                )
                .map_err(crate::NativeError::Recording)?;
                Some((kernel(size, layout, features, Pass::LocalResume)?, scratch))
            } else {
                None
            };
            self.frame_seed = frame_seed;
            self.photons = emission;
            self.kernel = Some((layout, features, step));
        }
        if spatial && self.indirect.is_none() {
            let height = size[1]
                .checked_mul(3)
                .ok_or_else(|| invalid("indirect atlas extent"))?;
            self.indirect = Some((
                resident::texture(device, [size[0], height])?,
                resident::build(
                    size,
                    &["primary_hits", "layers", "unfiltered"],
                    "",
                    "",
                    include_str!("../../../../shaders/sampling/scene/indirect_filter.hlsli"),
                )?,
            ));
        } else if !spatial {
            self.indirect = None;
        }
        if sorted && self.direct.is_none() {
            self.direct = Some(resident::texture(device, size)?);
        } else if !sorted {
            self.direct = None;
        }
        let step = &self
            .kernel
            .as_ref()
            .ok_or_else(|| invalid("missing reference shader"))?
            .2;
        let [reverse, mask] = primary.camera_flags()?;
        let mut raw = vec![[0u32; 4]; 23 + usize::from(deferred)];
        if deferred {
            raw[23] = [
                lamps[0],
                lamps[1],
                count_lamps,
                primary.raster_bits.unwrap_or(0),
            ];
            if features.daylight {
                let sky = lights
                    .extra
                    .environment
                    .as_ref()
                    .ok_or_else(|| invalid("missing sky for daylight sampling"))?;
                raw.push(sky.sky_projection());
            }
        }
        if let Some(f) = input
            .filter
            .filter(|_| filter.is_some() || features.rr_glass)
        {
            // Row 24 is reserved for a stratified daylight projection.
            raw.resize(25, [0; 4]);
            raw.push(f.view_z.map(f32::to_bits));
            raw.push([f.shift[0].to_bits(), f.shift[1].to_bits(), 0, 0]);
        }
        if let Some([x, y]) = film {
            // Projection displacement, in pixels. Undo it for samples
            // whose positions are specified in the unshifted film.
            raw[22][3] = raw.len() as u32;
            raw.push([x.to_bits(), y.to_bits(), 0, 0]);
        }
        if let Some(seeds) = input.frame_seeds {
            let grid =
                frame_cache::Grid::prepare(&mut self.frame_grid, &scene.map.adapter, seeds.count)?;
            raw[18] = [seeds.count, seeds.rows, grid.slots(), seeds.scale.to_bits()];
        } else {
            self.frame_grid = None;
        }
        if self.restir_pt.is_some() {
            raw[18][2] = scene.keys.len() as u32;
        }
        let stamp = if let Some(pt) = self.restir_pt.filter(|pt| pt.max_history > 0) {
            // The second motion vector projects the previous occluder
            // with the *current* camera. Row W is already in raw[11].
            let vp = primary
                .snapshot()
                .ok_or_else(|| invalid("missing current projection"))?
                .0;
            raw[18][3] = raw.len() as u32;
            for row in vp.transpose().to_cols_array_2d().iter().take(2) {
                raw.push(row.map(f32::to_bits));
            }
            let stamp =
                reservoir::Stamp::capture(primary, &set, input.settings, self.roulette_scale)?;
            let continuous = reservoir::History::prepare(
                &mut self.reservoirs,
                &scene.map.adapter,
                size,
                pt,
                &stamp,
            )?;
            raw[18][0] = u32::from(continuous);
            raw[18][1] = pt.max_history;
            Some(stamp)
        } else {
            self.reservoirs = None;
            None
        };
        // Uniform for the whole view. Changing the threshold does not
        // require a new shader permutation or an additional binding.
        raw[17][2] = self.roulette_scale.unwrap_or_default().to_bits();
        raw[17][3] = self.photon_radius.to_bits();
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
                input.raster.is_none()
                    && self
                        .adaptive
                        .as_ref()
                        .is_some_and(|h| h.moments.valid(primary, &set)),
            );
        } else {
            self.adaptive = None;
        }
        let mut pose = None;
        if self.optical {
            // Direct RR has already written both motion vectors to the SDK.
            // Only object IDs, distance and tagged daylight survive the frame.
            // Keep the previous slot readable across a layout change.
            let extent = [
                size[0],
                if filter.is_some() {
                    size[1]
                } else {
                    2 * size[1]
                },
            ];
            if let Some([_, next]) = &mut self.secondary {
                if next.size != extent {
                    *next = resident::texture(device, extent)?;
                }
            } else {
                self.secondary = Some([
                    resident::texture(device, extent)?,
                    resident::texture(device, extent)?,
                ]);
            }
        } else {
            self.secondary = None;
        }
        let surface_motion = filter.is_some() || stamp.is_some();
        if self.optical || surface_motion {
            if let Some((camera, snapshot)) = primary.prior_view()
                && (!self.optical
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
                if stamp.is_some() {
                    raw[18][0] = 0;
                }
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
        raw.extend_from_slice(super::energy::table());
        if palette.has_solids {
            raw[12][3] = raw.len() as u32;
            raw.extend_from_slice(super::energy::glass());
        }
        raw[1][2] = raw.len() as u32;
        raw[1][3] = set.mesh_ranges.len() as u32;
        raw.extend_from_slice(&set.mesh_ranges);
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
        let mut cfg = lights.lighting_params(size);
        raw[4][0] = u32::from(input.settings.mode == super::TransportMode::Hybrid);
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
        let frame = if input.settings.mode == super::TransportMode::Reference {
            0
        } else {
            input.settings.frame
        };
        cfg[0] = [size[0], size[1], set.active, frame];
        cfg[1] = [sampler.seed, sampler.bits, ROUTES.packed(), 0];
        let stride = if local {
            features.local_stride(layout)
        } else {
            144 + 32 * u32::from(sorted)
                + 64 * u32::from(palette.has_solids)
                + 48 * u32::from(layout.pages > 0)
                + 112 * u32::from(self.split || self.guiding)
                + 16 * u32::from(self.guiding)
        };
        // Row 5.xy belongs to the IES directory, even when it is empty.
        raw[3][3] = stride;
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
            set.leaf_base(),
        ];
        self.published = None;
        // One sample per pixel owns the local slot. Accumulate in sample
        // order between passes, never allocate one queue per SPP.
        let paths_per_step = if wave || local { 1 } else { 4 };
        if spatial || limit > paths_per_step {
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
            let emitters = b.import_texture(&set.data)?;
            let sky = if let Some(env) = &lights.extra.environment {
                b.import_texture(env.distribution(features.stratified_sky)?)?
            } else {
                emitters
            };
            // Keep the shared binding layout, but don't allocate and dispatch
            // a hierarchy builder when both MIS directions use unit mass.
            let tree = if matches!(
                features.lights,
                LightSelection::Tree | LightSelection::Pair | LightSelection::ProjectedSky
            ) {
                b.import_texture(set.hierarchy()?)?
            } else {
                emitters
            };
            let shared = [
                emitters,
                tree,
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
                // No shader variant in this mode reads primary_hits.
                // Bind an initialized SRV without allocating another atlas.
                if input.settings.mode != super::TransportMode::Path
                    || (self.split && filter.is_none())
                    || self.guiding
                    || adaptive
                    || input.raster.is_some()
                {
                    return Err(invalid(
                        "primary visibility required for transport features",
                    ));
                }
                sky
            } else {
                b.import_texture(input.raster.unwrap_or_else(|| primary.hits()))?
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
            let mut targets = Vec::new();
            let surface = if let Some(f) = filter {
                for t in f.planes {
                    targets.push(b.overwrite_texture(t)?);
                }
                None
            } else if let Some([normal, base, f0]) = rr_surface {
                Some([
                    b.overwrite_texture(normal)?,
                    b.overwrite_texture(base)?,
                    b.overwrite_texture(f0)?,
                ])
            } else {
                None
            };
            let optics = if let Some([prior, next]) = &self.secondary {
                Some([
                    if let Some(t) = pose {
                        b.import_texture(t)?
                    } else {
                        sky
                    },
                    if raw[12][0] != 0 {
                        b.import_texture(prior)?
                    } else {
                        sky
                    },
                    if first == 0 {
                        b.overwrite_texture(next)?
                    } else {
                        b.import_texture(next)?
                    },
                ])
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
            let direct = self
                .direct
                .as_ref()
                .map(|d| b.overwrite_texture(d))
                .transpose()?;
            let layers = self
                .indirect
                .as_ref()
                .map(|(t, _)| b.overwrite_texture(t))
                .transpose()?;
            let queue = if wave {
                Some(super::wavefront::Queue::new(&mut b, size, stride)?)
            } else {
                None
            };
            let local_state = self
                .local_resume
                .as_ref()
                .map(|(_, scratch)| {
                    scratch
                        .bind(&mut b.batch)
                        .map(crate::NativeShaderResource)
                        .map_err(crate::NativeError::Recording)
                })
                .transpose()?;
            let mut photon_inputs = None;
            for _ in 0..if wave && !sorted {
                (64 / (options.max_bounces + 2)).max(1)
            } else if local && compact {
                // The allocator and its indirect tail share one submission.
                limit
            } else {
                16
            } {
                let count = (limit - first).min(paths_per_step);
                cfg[3][2..].fill(0);
                cfg[1][3] = first;
                cfg[5] = [count, options.max_bounces, options.samples, sampling as u32];
                let mut args = vec![if wave {
                    shared[3]
                } else {
                    b.buffer(bytemuck::bytes_of(&cfg).to_vec())?
                }];
                args.extend(shared);
                args.push(prev);
                args.push(hits);
                args.extend(mask);
                let base = args.len();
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
                if features.film_single {
                    if guide_height != 0 {
                        args.push(aux[0]);
                    }
                } else if self.split {
                    args.extend([if first == 0 { sky } else { aux[1 - slot] }, aux[slot]]);
                }
                if let Some(f) = filter {
                    args.extend(f.method.radiance_inputs().iter().map(|&(i, _)| targets[i]));
                }
                if filter.is_some()
                    && let Some([_, _, target]) = optics
                {
                    args.push(target);
                }
                let primary_start = args.len();
                if let Some(f) = filter {
                    args.extend(f.method.surface_inputs().iter().map(|&(i, _)| targets[i]));
                }
                if let Some(inputs) = surface {
                    args.extend(inputs);
                }
                if let Some(inputs) = optics {
                    if filter.is_some() {
                        args.extend_from_slice(&inputs[..2]);
                    } else {
                        args.extend(inputs);
                    }
                }
                if surface_motion && optics.is_none() {
                    args.push(if let Some(t) = pose {
                        b.import_texture(t)?
                    } else {
                        sky
                    });
                }
                let primary_end = args.len();
                if let Some(inputs) = field {
                    args.extend(inputs);
                }
                args.extend(moments.into_iter().flatten());
                if let Some([list, _]) = tail {
                    args.push(list);
                }
                if let Some(queue) = &queue {
                    let reset = self
                        .reset
                        .as_ref()
                        .ok_or_else(|| invalid("missing path reset"))?;
                    let tail = args.len();
                    let last_depth = if sorted {
                        u32::from(options.max_bounces > 0)
                    } else {
                        options.max_bounces + 1
                    };
                    for depth in 0..=last_depth {
                        cfg[5][0] = depth;
                        args[0] = b.buffer(bytemuck::bytes_of(&cfg).to_vec())?;
                        args.truncate(tail);
                        queue.bind(&mut b, reset, depth, shared[3], &mut args)?;
                        let packet = args.len();
                        if sorted {
                            args.push(sky);
                        }
                        args.extend_from_slice(&geometry);
                        args.push(images[slot]);
                        if depth > 0
                            && depth <= options.max_bounces
                            && set.active != 0
                            && let (Some(shadows), Some(direct)) = (&self.shadows, direct)
                        {
                            let mut shadow_args = args[..base].to_vec();
                            shadow_args.extend(queue.shadow_inputs());
                            shadow_args.extend_from_slice(&geometry);
                            shadow_args.push(direct);
                            b.record(shadows, &shadow_args)?;
                            args[packet] = direct;
                            queue.dispatch(&mut b, depth)?;
                        }
                        b.record(step, &args)?;
                        queue.dispatch(&mut b, depth)?;
                    }
                } else {
                    let grid_at = args.len();
                    if let Some(grid) = &self.frame_grid {
                        args.push(grid.clear(&mut b)?);
                    }
                    let pt = if let Some(history) = &self.reservoirs {
                        let banks = history.bind(&mut b)?;
                        args.extend(banks);
                        Some((history, banks[1]))
                    } else {
                        None
                    };
                    let queue_at = args.len();
                    args.extend(layers);
                    args.extend_from_slice(&geometry);
                    args.push(images[slot]);
                    // Complete all seeds before starting any band. The same
                    // full-screen grid supplies every subsequent lookup.
                    if let Some(seed) = &self.frame_seed {
                        b.record(seed, &args)?;
                    }
                    if let Some((resume, _)) = &self.local_resume {
                        let [cols, rows] = local_grid(size);
                        let count = cols
                            .checked_mul(rows)
                            .ok_or_else(|| invalid("local tile count"))?;
                        let state =
                            local_state.ok_or_else(|| invalid("missing Local path storage"))?;
                        // Only counts need clearing. Every reserved record is
                        // initialized before the suffix can consume it.
                        let counts = b.buffer(vec![0; count as usize * 4])?;
                        args.splice(queue_at..queue_at, [state, counts]);
                        // Match the suffix shader's bindings. Only the producer reads the
                        // prior poses and optical history or writes the next history.
                        let mut suffix = (features.distance_suffix() || features.filter.is_some())
                            .then(|| {
                                let mut bindings = args.clone();
                                bindings.drain(grid_at..queue_at);
                                bindings.drain(primary_start..primary_end);
                                bindings
                            });
                        for row in (0..rows).step_by(features.local_rows as usize) {
                            // gates.zw address the current band and its first counter.
                            // Keep pixel coordinates and sample domains global.
                            if row != 0 {
                                cfg[3][2] = row * LOCAL_SIDE;
                                cfg[3][3] = row * cols;
                                args[0] = b.buffer(bytemuck::bytes_of(&cfg).to_vec())?;
                            }
                            b.record(step, &args)?;
                            if let Some(bindings) = &mut suffix {
                                bindings[0] = args[0];
                                b.record(resume, bindings)?;
                            } else {
                                b.record(resume, &args)?;
                            }
                        }
                    } else {
                        b.record(step, &args)?;
                    }
                    if let Some((history, next)) = pt {
                        history.finish(&mut b, next)?;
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
                }
                prev = images[slot];
                slot = 1 - slot;
                first += count;
                if first == limit {
                    break;
                }
            }
            if let (Some(layers), Some((_, filter))) = (layers, &self.indirect) {
                // The completed samples wrote the direct term and three indirect
                // signals. Reuse the normal accumulation pair for composition.
                let mut params = resident::params(size);
                params[1][..3].copy_from_slice(&self.indirect_denoise.map(f32::to_bits));
                let config = b.buffer(bytemuck::bytes_of(&params).to_vec())?;
                b.record(filter, &[config, hits, layers, prev, images[slot]])?;
                slot = 1 - slot;
            }
            let last = b.submit()?;
            if first == limit {
                if let (Some(history), Some(stamp)) = (&mut self.reservoirs, stamp) {
                    history.publish(stamp, raw[18][0] != 0);
                }
                if let Some(images) = &mut self.secondary {
                    images.swap(0, 1);
                    self.predecessor =
                        Some((std::rc::Rc::downgrade(&primary.stream), primary.serial));
                }
                if let Some(h) = &mut self.adaptive {
                    h.moments
                        .publish(input.raster.is_none().then_some(primary), &set);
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
