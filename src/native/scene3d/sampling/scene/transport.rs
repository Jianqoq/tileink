//! All three modes share exactly one radiance kernel. Only primary
//! visibility, frame addressing and ownership of next-event samples differ.
use super::super::{Sampler, Sequence, Sequences};
use super::{
    EnhancedLights, GpuLightSampler, GpuLights, GpuReferenceTracer, GpuVisibility, LightDraw,
    LightReuse, LightSelection, LightStrategy, PrefixProposal, QueryView, ReferenceSettings,
    RestirLights, Result, invalid,
};
use crate::{NativeSubmission, NativeTexture};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TransportMode {
    /// Reuse the visibility pass, trace secondary rays.
    Hybrid,
    /// Trace camera and continuation rays. Reuse locks the camera sample
    /// to the receiver centre so the path and the bank see the same face.
    #[default]
    Path,
    /// Independent jittered camera addresses, no history, fixed frame zero.
    Reference,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TransportReuse {
    #[default]
    Off,
    Direct,
    /// Exactly one relay, replayed using its original random numbers.
    Indirect,
    /// Positive prefix lengths, direct lighting stays independent.
    Path,
    /// One reservoir covers zero through `max_bounces` inclusive.
    Enhanced,
}
impl TransportReuse {
    fn plan(self, depth: u32) -> Result<Option<(RestirLights, u32, u32)>> {
        if self == Self::Off {
            return Ok(None);
        }
        let (lo, hi) = match self {
            Self::Direct => (0, 0),
            Self::Indirect => (1, 1),
            Self::Path => (1, depth),
            Self::Enhanced => (0, depth),
            Self::Off => unreachable!(),
        };
        if lo > hi || hi > depth || hi > 7 {
            return Err(invalid("invalid reservoir depth"));
        }
        let strategy = match self {
            Self::Direct => LightStrategy::Direct,
            Self::Indirect => LightStrategy::Indirect,
            Self::Path => LightStrategy::Path { max_bounces: hi },
            Self::Off => unreachable!(),
            Self::Enhanced => LightStrategy::Enhanced(EnhancedLights {
                min_bounces: lo,
                max_bounces: hi,
                prefix: PrefixProposal::Surface,
                ..Default::default()
            }),
        };
        Ok(Some((
            RestirLights {
                strategy,
                // Replaying a whole path costs more than replaying one light.
                // Bound spatial replay work independently of path length.
                neighbors: if self == Self::Direct { 4 } else { 1 },
                budget: super::CandidateBudget::Fixed(if self == Self::Direct { 4 } else { 2 }),
                ..Default::default()
            },
            lo,
            hi,
        )))
    }
}

#[derive(Clone, Copy, Debug)]
pub struct TransportSettings {
    pub mode: TransportMode,
    pub frame: u32,
    pub rays: ReferenceSettings,
    pub reuse: TransportReuse,
    /// Selection for the reused connection. Independent NEE uses the light BVH.
    pub selection: LightSelection,
}
impl Default for TransportSettings {
    fn default() -> Self {
        Self {
            mode: TransportMode::Path,
            frame: 0,
            rays: ReferenceSettings {
                samples: 1,
                ..Default::default()
            },
            reuse: TransportReuse::Off,
            selection: LightSelection::LightBvh,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Inputs<'a> {
    pub history: Option<&'a super::radiance::History>,
    pub settings: TransportSettings,
    pub bank: Option<(&'a NativeTexture, u32, u32)>,
    pub raster: Option<&'a NativeTexture>,
    pub filter: Option<super::FilterInputs<'a>>,
}

/// Unfiltered GPU inputs from a single, matching visibility generation.
/// This does not pretend a combined signal is a demodulated NRD signal.
pub struct TransportSignals<'a> {
    /// Six full-resolution rows of planes, top to bottom: diffuse and
    /// specular radiance (alpha = energy-weighted hit distance), world
    /// normal/roughness, diffuse albedo, F0 and unfiltered emission.
    /// Multisample Hybrid reconstruction appends an off-surface RGB
    /// contribution and the signed guide coverage. Its magnitude is the
    /// fraction on the guide. Negative indicates only directly visible
    /// emission or sky, with no scattered radiance in any sample.
    /// A single filter opting out of split RGB may instead receive four
    /// planes for 1 SPP Local: diffuse/specular distance in xy, normal and
    /// roughness, albedo, and F0 with the dominant specular distance.
    /// With optional `RayPass::surface_targets` the atlas can shrink to
    /// just the first plane. Read the dominant hit distance from the
    /// second plane of secondary (w) in this case.
    pub split: Option<&'a NativeTexture>,
    /// Reflection xy and refraction zw in pixels, then surface and target
    /// identities. Magnitudes >= 1e5 reject history at a cut or disocclusion.
    /// Only for a single filter opting into `RayPlugin::separates_sunlight`
    /// with a one-plane split atlas, a negative receiver ID instead marks
    /// an untracked rough sheet. The remaining three channels are its
    /// scene-linear, visible direct sunlight, already included in radiance.
    /// It has no dominant optical hit. All other IDs retain their meaning.
    pub secondary: Option<&'a NativeTexture>,
    /// Linear combined radiance and valid sample fraction.
    pub radiance: &'a NativeTexture,
    /// Planes contain normal/depth, face/barycentrics, motion and world position.
    pub visibility: &'a NativeTexture,
    /// Full or core material atlas with linear base color, roughness and normal.
    pub materials: &'a NativeTexture,
}

/// Selects the independent path estimator. The offline reference always
/// uses Independent to keep the comparison free of shared sampling errors.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u32)]
pub enum PathSampling {
    #[default]
    Independent,
    /// Independently scrambled 2D Sobol nets. Increasing the fixed sample
    /// count preserves earlier draws for the same pixel, frame and domain.
    Stratified,
    /// At 3+ SPP, reduce budgets under a predicted error target and
    /// redistribute spare samples by material risk and segment count.
    Adaptive,
    /// Owen nets with a spatiotemporal blue-noise digital shift for early vertices.
    BlueNoise,
}
/// All schedules use identical camera samples and scattering equations.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PathSchedule {
    #[default]
    Megakernel,
    /// Pack surviving paths within 40x40 regions in all transport modes.
    /// Trades auxiliary GPU memory for denser continuation waves. Depths
    /// below two have no eligible suffix and use the megakernel. Compatible
    /// Vulkan RR cutout paths can also run as one inline ray-generation
    /// dispatch, reported as `Megakernel` by `active_schedule`.
    Local,
    /// Compact surviving paths and launch the next bounce indirectly.
    Wavefront,
    /// Sort first-hit extensions by material, batch shadow queries and fuse the sparse tail.
    Sorted,
}
#[expect(
    clippy::struct_excessive_bools,
    reason = "The sampling, output and guide switches are orthogonal."
)]
pub struct GpuTransport {
    pub schedule: PathSchedule,
    cache: super::RadianceCache,
    nrc_training_percent: f32,
    cache_history: Option<super::radiance::History>,
    transport_job: Option<NativeSubmission>,
    /// Split diffuse-to-glossy paths at their first relay. Optional because
    /// extra suffix draws cost GPU time even when the light is not visible.
    pub caustic_splitting: bool,
    /// World-space search radius in metres. Zero disables photon emission.
    /// With merging off, deposits only guide the camera proposal.
    pub photon_radius: f32,
    /// Experimental finite-area emitter connections and surface merging.
    /// Requires a positive `photon_radius`, Megakernel or Local scheduling, no
    /// caustic splitting, no reservoir replay and no radiance cache.
    /// The finite merge radius introduces bias. Disabled by default.
    pub vertex_merging: bool,
    /// Two or four independent suffixes share one pixel sample and its prefix.
    pub caustic_branches: u32,
    /// Emit guide-aligned diffuse and specular signals. Viewport Hybrid
    /// keeps other surfaces separate when sampling across a pixel.
    /// Off by default to avoid auxiliary allocations.
    pub split_signals: bool,
    /// Track virtual images through smooth dielectric and metal interfaces.
    pub secondary_motion: bool,
    /// Learn a world-space diffuse direction from nearby previous receivers.
    /// Only independent paths are guided. Reservoir replay keeps its original PDF.
    pub path_guiding: bool,
    /// Frames between cache training submissions after warmup (1..=8).
    pub cache_interval: u32,
    /// Include the discrete selection mass in both power-heuristic weights.
    pub joint_mis: bool,
    pub sampling: PathSampling,
    /// Target standard error of log2(1 + luminance). Zero keeps the full
    /// stratified budget. The estimate is based only on earlier frames.
    pub adaptive_target_error: f32,
    core: GpuReferenceTracer,
    sampler: Option<GpuLightSampler>,
    sampling_job: Option<NativeSubmission>,
    guides: Option<(std::rc::Weak<()>, u64)>,
}
impl GpuTransport {
    pub const DEFAULT_ADAPTIVE_TARGET_ERROR: f32 = 0.01;

    /// Opt in to timing multi-submit renders. Waiting on the last submission
    /// covers earlier work, but its timestamp range does not include it.
    pub fn capture_chunks(&mut self, enabled: bool) {
        self.core.chunks = enabled.then(Vec::new);
    }
    /// Earlier integration batches in order, excluding the final submission.
    pub fn drain_chunks(&mut self) -> impl Iterator<Item = NativeSubmission> + '_ {
        self.core.chunks.iter_mut().flat_map(|jobs| jobs.drain(..))
    }

    /// # Errors
    /// Returns allocation errors from the floating-point accumulation images.
    pub fn new(primary: &GpuVisibility) -> Result<Self> {
        Ok(Self {
            schedule: PathSchedule::default(),
            cache: super::RadianceCache::Native,
            nrc_training_percent: super::RadianceCache::DEFAULT_NRC_TRAINING_PERCENT,
            cache_history: None,
            transport_job: None,
            caustic_splitting: false,
            photon_radius: 0.,
            vertex_merging: false,
            caustic_branches: 2,
            split_signals: false,
            secondary_motion: true,
            path_guiding: false,
            cache_interval: 1,
            joint_mis: true,
            sampling: PathSampling::default(),
            adaptive_target_error: Self::DEFAULT_ADAPTIVE_TARGET_ERROR,
            core: GpuReferenceTracer::new(primary)?,
            sampler: None,
            sampling_job: None,
            guides: None,
        })
    }
    /// # Errors
    /// Returns an error for stale geometry, invalid path bounds or a GPU failure.
    pub fn render(
        &mut self,
        scene: &QueryView,
        primary: &GpuVisibility,
        lights: &GpuLights,
        settings: TransportSettings,
    ) -> Result<NativeSubmission> {
        self.render_with_filter(scene, primary, lights, settings, None)
    }
    pub(in crate::native::scene3d) fn render_with_filter(
        &mut self,
        scene: &QueryView,
        primary: &GpuVisibility,
        lights: &GpuLights,
        settings: TransportSettings,
        filter: Option<super::FilterInputs<'_>>,
    ) -> Result<NativeSubmission> {
        self.core.schedule = self.schedule;
        self.core.joint_mis = self.joint_mis;
        self.sampling_job = None;
        self.transport_job = None;
        self.guides = None;
        let cached =
            self.cache != super::RadianceCache::Native && settings.mode != TransportMode::Reference;
        if cached && !(1..=8).contains(&self.cache_interval) {
            return Err(invalid("cache interval must be 1..=8"));
        }
        if cached && settings.reuse != TransportReuse::Off {
            return Err(invalid(
                "a cached prefix cannot also be owned by a reservoir",
            ));
        }
        self.core.split =
            (self.split_signals || cached) && settings.mode != TransportMode::Reference;
        self.core.guiding = self.path_guiding
            && settings.mode != TransportMode::Reference
            && (settings.reuse == TransportReuse::Off || settings.rays.samples > 1);
        self.core.optical = self.core.split && self.split_signals && self.secondary_motion;
        if cached {
            let set = lights.resolve(scene)?;
            if !self
                .cache_history
                .as_ref()
                .is_some_and(|h| h.valid(primary, &set))
            {
                self.cache_history = Some(super::radiance::History::new(
                    primary,
                    &set,
                    self.cache,
                    self.nrc_training_percent,
                )?);
            }
        } else {
            self.cache_history = None;
        }
        self.core.vertex_merging = self.vertex_merging && settings.mode != TransportMode::Reference;
        self.core.photon_radius = if settings.mode == TransportMode::Reference {
            0.
        } else {
            self.photon_radius
        };
        self.core.caustics = if self.caustic_splitting && settings.mode != TransportMode::Reference
        {
            self.caustic_branches
        } else {
            1
        };
        let reuse = settings.reuse.plan(settings.rays.max_bounces)?;
        let bank = if let Some((params, lo, hi)) = reuse {
            if settings.mode == TransportMode::Reference
                || settings.rays.samples == 0
                || settings.rays.exterior_ior != 1.
            {
                return Err(invalid(
                    "reservoirs require real-time samples and unit exterior IOR",
                ));
            }
            if self.sampler.is_none() {
                self.sampler = Some(GpuLightSampler::new(primary)?);
            }
            let sampler = self
                .sampler
                .as_mut()
                .ok_or_else(|| invalid("missing light sampler"))?;
            sampler.reuse = LightReuse::Restir(params);
            sampler.selection = settings.selection;
            sampler.usage = super::light_reuse::BankUse::Replay;
            let sequence = Sampler::new(
                settings.rays.seed ^ 0xb302_ad9b,
                Sequences::uniform(Sequence::Pcg),
                64,
            )
            .map_err(|e| invalid(&e.to_string()))?
            .frame(settings.frame);
            self.sampling_job = Some(sampler.run(
                scene,
                primary,
                lights,
                LightDraw {
                    sampler: sequence,
                    index: 0,
                    mask: 255,
                },
            )?);
            Some((
                sampler
                    .output()
                    .ok_or_else(|| invalid("missing reservoir output"))?,
                lo,
                hi,
            ))
        } else {
            self.sampler = None;
            None
        };
        self.core.sampling = self.sampling;
        self.core.adaptive_target_error = self.adaptive_target_error;
        let mut job = self.core.integrate(
            scene,
            primary,
            lights,
            Inputs {
                settings,
                history: self.cache_history.as_ref(),
                bank,
                raster: None,
                filter,
            },
        )?;
        if let Some(h) = self.cache_history.as_mut() {
            if h.due(primary, self.cache_interval) {
                self.transport_job = Some(job);
                job = h.update(
                    primary,
                    self.core
                        .guides()
                        .ok_or_else(|| invalid("missing cache training plane"))?,
                )?;
            } else {
                h.reuse(primary);
            }
        }
        if settings.mode == TransportMode::Hybrid
            || self.core.split
            || (bank.is_some() && settings.rays.samples == 1)
        {
            self.guides = Some((std::rc::Rc::downgrade(&primary.stream), primary.serial));
        }
        Ok(job)
    }
    /// Use an engine-supplied four-plane RGBA32F visibility atlas in the
    /// `GpuVisibility::hits` layout. The caller owns the matching camera, TLAS
    /// slot/primitive IDs and perspective-correct barycentrics.
    /// # Errors
    /// External hits cannot be paired with a reservoir built on another atlas.
    pub fn render_raster(
        &mut self,
        scene: &QueryView,
        primary: &GpuVisibility,
        lights: &GpuLights,
        hits: &NativeTexture,
        settings: TransportSettings,
    ) -> Result<NativeSubmission> {
        if settings.mode != TransportMode::Hybrid
            || settings.reuse != TransportReuse::Off
            || hits.size() != primary.hits().size()
            || hits.format != primary.hits().format
            || hits.array
            || !hits.context.shares_device(&primary.hits().context)
        {
            return Err(invalid("invalid external visibility for hybrid transport"));
        }
        self.sampler = None;
        self.cache_history = None;
        self.transport_job = None;
        self.core.schedule = self.schedule;
        self.core.joint_mis = self.joint_mis;
        self.core.split = false;
        self.core.guiding = false;
        self.core.optical = false;
        self.core.vertex_merging = self.vertex_merging;
        self.core.photon_radius = self.photon_radius;
        self.core.caustics = if self.caustic_splitting {
            self.caustic_branches
        } else {
            1
        };
        self.sampling_job = None;
        self.guides = None;
        self.core.sampling = self.sampling;
        self.core.adaptive_target_error = self.adaptive_target_error;
        self.core.integrate(
            scene,
            primary,
            lights,
            Inputs {
                settings,
                history: None,
                bank: None,
                raster: Some(hits),
                filter: None,
            },
        )
    }
    /// Take the optional reservoir submission for timing. The integration
    /// fence already covers this queue dependency when not profiling.
    pub const fn take_sampling_submission(&mut self) -> Option<NativeSubmission> {
        self.sampling_job.take()
    }
    /// Optional integration timer preceding a cache update.
    pub const fn take_transport_submission(&mut self) -> Option<NativeSubmission> {
        self.transport_job.take()
    }
    /// Log luminance mean, temporal variance, effective age and number of
    /// paths allocated before optional caustic splitting. Only when
    /// adaptive allocation is active (3+ SPP with a positive target).
    #[must_use]
    pub fn allocation_history(&self) -> Option<&NativeTexture> {
        self.core.output()?;
        Some(&self.core.adaptive.as_ref()?.moments.samples[0])
    }
    /// Set the percentage of pixels used for NRC training. An unchanged value preserves learning.
    /// Use a value in (0, 100]. `SHaRC` has its own update policy.
    pub fn set_nrc_training_percent(&mut self, percent: f32) {
        if self.nrc_training_percent.to_bits() != percent.to_bits() {
            self.nrc_training_percent = percent;
            if matches!(self.cache, super::RadianceCache::Nrc { .. }) {
                self.cache_history = None;
            }
        }
    }
    /// Invalidate learned data on a material edit, scene cut or policy change.
    pub fn set_cache(&mut self, cache: super::RadianceCache) {
        self.cache = cache;
        self.cache_history = None;
    }
    pub(in crate::native::scene3d) const fn set_deferred_direct(
        &mut self,
        enabled: bool,
        denoise: [f32; 3],
        roulette: bool,
    ) {
        self.core.deferred_direct = enabled;
        self.core.indirect_denoise = denoise;
        self.core.path_roulette = enabled && roulette;
    }
    pub(in crate::native::scene3d) fn set_distance_guides(
        &mut self,
        targets: Option<[NativeTexture; 3]>,
        separate_sunlight: bool,
    ) {
        self.core.separate_sunlight = separate_sunlight;
        self.core.shared_guides = targets;
        self.core.distance_guides = true;
    }
    pub(in crate::native::scene3d) const fn set_hybrid_film(&mut self, shift: Option<[f32; 2]>) {
        self.core.hybrid_film = shift;
    }
    pub(in crate::native::scene3d) const fn has_coverage(&self) -> bool {
        self.core.hybrid_film.is_some() && self.core.split
    }
    pub(in crate::native::scene3d) fn accumulation_bytes(&self) -> u64 {
        self.core.accumulation_bytes()
    }
    /// Schedule used for the most recently published radiance image.
    #[must_use]
    pub fn active_schedule(&self) -> Option<PathSchedule> {
        self.core.active_schedule()
    }
    /// Linear RGB, fraction of valid samples in alpha. No temporal filtering.
    #[must_use]
    pub fn output(&self) -> Option<&NativeTexture> {
        self.core.output()
    }
    /// Only the visibility generation used for the first sample supplies
    /// valid guides. External G-buffers have no matching generation here.
    #[must_use]
    pub fn signals<'a>(&'a self, primary: &'a GpuVisibility) -> Option<TransportSignals<'a>> {
        if !self.matches_primary(primary) {
            return None;
        }
        Some(TransportSignals {
            split: self.core.guides(),
            secondary: self.optical_motion(),
            radiance: self.output()?,
            visibility: primary.hits(),
            materials: primary.current_materials()?,
        })
    }
    fn matches_primary(&self, primary: &GpuVisibility) -> bool {
        self.guides.as_ref().is_some_and(|(stream, serial)| {
            stream.ptr_eq(&std::rc::Rc::downgrade(&primary.stream)) && *serial == primary.serial
        })
    }
    /// The lighting kernel has already decoded the primary material for
    /// these guides. The SDKs never consume the optional material atlas.
    pub(super) fn matching_split(&self, primary: &GpuVisibility) -> Result<&NativeTexture> {
        if !self.matches_primary(primary) {
            return Err(invalid("stale primary guides"));
        }
        self.core
            .guides()
            .ok_or_else(|| invalid("split path signals required"))
    }
    pub(super) fn direct_filter(&self, primary: &GpuVisibility) -> Option<super::RayFilter> {
        self.matches_primary(primary)
            .then(|| self.core.direct_filter())
            .flatten()
    }
    pub(super) fn has_daylight(&self) -> bool {
        self.core.has_daylight()
    }
    pub(super) fn optical_motion(&self) -> Option<&NativeTexture> {
        self.core.secondary.as_ref().map(|x| &x[0])
    }
}
