//! Compile-time transport features and the corresponding shader bindings.
use super::super::{
    program::{Launch, lighting_kernel},
    resident,
};
use super::reference::ROUTES;
use super::{Layout, PathEntry, Result, VertexFetch};
use crate::ShaderPipeline;

// Keep the medium stack out of programs that cannot
// use them. Palette edits and strategy changes participate in this key.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Signals {
    Color,
    Split,
    Distances,
    SharedDistances,
    Coverage,
}
impl Signals {
    const fn distances(self) -> bool {
        matches!(self, Self::Distances | Self::SharedDistances)
    }
}
// Environment and a single finite emitter have equal selection mass,
// but different sampling code. Include that distinction in the kernel key.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum LightSelection {
    Tree,
    Pair,
    ProjectedSky,
    AtMostOne,
    SkyOnly,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum MaskSampling {
    General,
    Repeat,
    CornerRepeat,
    PackedCorners,
    SingleCutout,
}
impl MaskSampling {
    pub(super) fn for_scene(scene: &super::QueryView, local: bool, linear_repeat: bool) -> Self {
        if scene.extended || !scene.opacity.repeat_bilinear() {
            Self::General
        } else if local && scene.irregular_masks == 0 {
            if scene.opacity.taps().is_none() {
                Self::CornerRepeat
            } else if linear_repeat && scene.opacity.single_cutout() {
                Self::SingleCutout
            } else {
                Self::PackedCorners
            }
        } else {
            Self::Repeat
        }
    }
    pub(super) const fn packed(self) -> bool {
        matches!(self, Self::PackedCorners | Self::SingleCutout)
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "Independent HLSL compilation switches."
)]
pub(super) struct Features {
    pub surface_hits: bool,
    pub raster_ids: bool,
    pub inline_path: bool,
    pub frame_cache: Option<super::radiance::SeedGrid>,
    pub restir_pt: Option<super::RestirPtEnhanced>,
    pub pt_shuffle: bool,
    pub tile_record: bool,
    pub filter: Option<super::RayFilter>,
    pub film: bool,
    pub film_single: bool,
    pub filtered_path: bool,
    pub standalone: bool,
    // Some selects the fused shader body independently of how it is launched.
    pub fused_entry: Option<PathEntry>,
    pub dense_local: bool,
    pub fixed_level_queue: bool,
    pub vertex_fetch: VertexFetch,
    pub progressive: bool,
    pub opaque: bool,
    pub diffuse_only_transmission: bool,
    pub adaptive: bool,
    pub compact: bool,
    pub blue: bool,
    pub optical: bool,
    pub rr_glass: bool,
    pub guided: bool,
    pub signals: Signals,
    pub volume: bool,
    pub open_only: bool,
    pub single_solid: bool,
    pub standard: bool,
    pub base_map_only: bool,
    pub linear_maps: bool,
    pub linear_repeat: bool,
    pub linear_page: bool,
    pub rough_base: bool,
    pub white_specular: bool,
    pub terminal_visibility: bool,
    pub masks: MaskSampling,
    pub area_only: bool,
    pub ies_profiles: bool,
    pub cdf_tree: bool,
    pub stratified_sky: bool,
    pub daylight: bool,
    pub lights: LightSelection,
    pub roulette: bool,
    pub wave: bool,
    pub sorted: bool,
    pub deferred: bool,
    pub distant: bool,
    pub single_sun: bool,
    pub local_rows: u32,
    pub local_single: bool,
    pub clustered: bool,
    pub spatial: bool,
    pub punctual: bool,
    pub photons: bool,
    pub vcm: bool,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Pass {
    Integrate,
    FrameSeed,
    LocalResume,
    Allocate,
    Shadow,
    Emit,
}
// One region spans five 8x8 groups on each axis. The resume dispatch
// includes padding so that even a partial right/bottom region has all ranks.
pub(super) const LOCAL_SIDE: u32 = 40;
pub(super) fn local_grid(size: [u32; 2]) -> [u32; 2] {
    size.map(|n| n.div_ceil(LOCAL_SIDE))
}
impl Features {
    fn local_receiver(self) -> bool {
        self.lights != LightSelection::SkyOnly || !self.area_only
    }

    // Only hits enter the queue. With just the sun and sky there is no
    // emissive surface or panel to reweight against the previous sample.
    // A single filtered sample needs only the unfinished radiance split.
    // Coverage still uses the general record.
    pub(super) const fn local_cone(self) -> bool {
        self.single_sun
            && matches!(
                (self.signals, self.film_single),
                (Signals::Color, false)
                    | (
                        Signals::Split | Signals::Distances | Signals::SharedDistances,
                        true
                    )
            )
            && !self.guided
            && !self.spatial
            && !self.vcm
    }

    const fn fixed_local(self) -> bool {
        // Only the inline diffuse cutout variant uses the short roulette
        // record. Keep the other transport variants on their existing ABI.
        let no_refraction =
            self.inline_path && self.rough_base && self.diffuse_only_transmission && !self.volume;
        self.fixed_level_queue
            && (!self.roulette || no_refraction)
            && self.local_rows != 0
            && self.local_cone()
    }

    // The distance-only contract requires one sample and no split paths.
    // Its producer owns the first surface and both optical history planes.
    pub(super) const fn distance_suffix(self) -> bool {
        self.fixed_local() && self.optical && self.signals.distances()
    }

    // Exactly one unprofiled directional source and one environment.
    // Both producers resolve primary misses before a Local queue cut.
    // The alternate sampling density never crosses that cut.
    pub(super) fn can_split_daylight(self) -> bool {
        self.signals == Signals::SharedDistances
            && self.distance_suffix()
            && (self.deferred || self.inline_path)
            && self.distant
            && self.lights == LightSelection::Pair
            && self.stratified_sky
            && self.cdf_tree
            && self.rough_base
            && self.diffuse_only_transmission
            && !self.punctual
    }

    pub(super) fn local_size(self, size: [u32; 2]) -> [u32; 2] {
        [
            local_grid(size)[0] * LOCAL_SIDE,
            self.local_rows * LOCAL_SIDE,
        ]
    }

    // A single Path sample can publish its four immutable guide planes
    // before a queue cut. The two radiance planes belong to the path's
    // final writer. Neither pass needs to import a prior guide atlas.
    pub(super) fn plan_filtered_path(
        &mut self,
        layout: Layout,
        settings: super::TransportSettings,
        sampling: super::PathSampling,
        branches: u32,
    ) {
        self.filtered_path = settings.mode == super::TransportMode::Path
            && settings.rays.samples == 1
            && sampling == super::PathSampling::Stratified
            && branches == 1
            && self.signals == Signals::Split
            && self.optical
            && !self.film
            && !self.inline_path
            && !self.deferred
            && !self.guided
            && !self.photons
            && !self.spatial
            && self.standard
            // Cached paths only fuse for the fixed-map RR surface producer.
            // Its seed and lookup kernels can both publish final guides.
            // Keep general cache consumers on their existing visibility path.
            && ((layout.pages == 0 && self.frame_cache.is_none())
                || (self.linear_repeat && self.terminal_visibility && !self.volume));
        self.film_single |= self.filtered_path;
        self.progressive |= self.filtered_path;
    }

    // Without a medium stack or texture differentials, the filtered
    // surface kernel can keep the path in registers. Compaction still
    // pays for itself on paths with changing medium membership.
    const fn fused_surface_path(self) -> bool {
        self.filtered_path && !self.volume
    }

    // Only this fixed-level surface path has no consumer of the next
    // hit's geometry before the BSDF, and no light at a finite endpoint.
    pub(super) const fn distant_path(self) -> bool {
        self.fused_surface_path()
            && self.base_map_only
            && self.linear_repeat
            && self.terminal_visibility
            && self.distant
    }

    // The fused surface path owns the proposal and the escaping BSDF ray.
    // With no finite or mesh lights, the other active source must be a sun.
    pub(super) fn can_project_sky(
        self,
        joint_mis: bool,
        emitters: u32,
        sky: Option<[u32; 4]>,
    ) -> bool {
        self.distant_path()
            && self.standard
            && self.frame_cache.is_none()
            && self.restir_pt.is_none()
            && self.filter == Some(super::RayFilter::RayReconstruction(super::RayModel::F))
            && joint_mis
            && emitters == 2
            && matches!(sky, Some([1, 1, ..]))
    }

    pub(super) const fn uses_local_queue(self) -> bool {
        self.restir_pt.is_none()
            && self.local_rows != 0
            && (self.queues_cache_misses()
                || (self.fused_entry.is_none()
                    && !self.fused_surface_path()
                    && self.frame_cache.is_none()))
    }

    // Seeds always trace to completion. A packed record is reserved for
    // each possible miss in a band, even if the whole frame misses.
    const fn queues_cache_misses(self) -> bool {
        self.frame_cache.is_some() && self.tile_record
    }

    // Only the single-draw, fixed-LOD cutout kernels can use these schedules.
    // For Split, terminal_visibility proves filtered_local (one sample,
    // no coverage accumulation). film_single alone also permits multi-SPP.
    fn single_cutout_path(self) -> bool {
        let output = match self.signals {
            Signals::Color => self.local_single && !self.optical,
            Signals::Split => self.terminal_visibility && !self.film && !self.optical,
            Signals::SharedDistances => self.optical,
            Signals::Distances | Signals::Coverage => false,
        };
        let source = if self.inline_path {
            !self.deferred && !self.raster_ids && !self.punctual
        } else {
            self.deferred
        };
        output
            && source
            && self.fixed_local()
            && !self.clustered
            && !self.compact
            && !self.wave
            && !self.volume
            && self.rough_base
            && self.base_map_only
            && self.diffuse_only_transmission
            && self.masks == MaskSampling::SingleCutout
    }

    // The built-in encoders require a complete single sample, with a
    // single owner of the primary guides and no other atlas consumers.
    pub(super) fn accepts_filter(self, method: super::RayFilter) -> bool {
        if self.distant_path() {
            return self.signals == Signals::SharedDistances
                && self.optical
                && !self.uses_local_queue()
                && matches!(method, super::RayFilter::RayReconstruction(_));
        }
        (self.raster_ids || self.inline_path)
            && self.single_cutout_path()
            && matches!(
                (method, self.signals),
                (
                    super::RayFilter::RayReconstruction(_),
                    Signals::SharedDistances
                ) | (
                    super::RayFilter::Reblur | super::RayFilter::Relax,
                    Signals::Split
                )
            )
    }

    // A 40x40 region needs six bits per coordinate. The remaining
    // twenty bits must address *every* object, including off-screen hits.
    pub(super) fn can_pack_tile(self, backend: crate::NativeBackend, objects: usize) -> bool {
        const {
            assert!(LOCAL_SIDE <= 64);
        }
        if objects > 1 << 20 || !self.single_cutout_path() {
            return false;
        }
        if self.frame_cache.is_some() {
            // The inline RR path has no emissive surfaces, medium boundary
            // or cone state to replay. Its direct guides are single-owner.
            return self.inline_path
                && self.signals == Signals::SharedDistances
                && matches!(self.filter, Some(super::RayFilter::RayReconstruction(_)));
        }
        backend == crate::NativeBackend::Dx12
            && (self.raster_ids || (self.inline_path && self.uses_local_queue()))
            && self.signals == Signals::Color
    }

    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub(super) fn fused_grid(
        self,
        backend: crate::NativeBackend,
        method: Option<super::RayFilter>,
        size: [u32; 2],
    ) -> Option<[u32; 2]> {
        if self.restir_pt.is_some_and(|pt| pt.spatial_reuse) {
            return None;
        }
        // DXR shares the single-pass RR entry. Continuation queues and
        // workgroup-based passes must keep their compute entry points.
        match backend {
            crate::NativeBackend::Vulkan => self.inline_ray_grid(size),
            crate::NativeBackend::Dx12
                if self.distant_path()
                    && self.restir_pt.is_none()
                    && method.is_some_and(|m| self.accepts_filter(m)) =>
            {
                self.inline_ray_grid(size)
            }
            _ => None,
        }
    }

    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub(super) fn inline_ray_grid(self, [w, h]: [u32; 2]) -> Option<[u32; 2]> {
        if self.single_cutout_path() || self.distant_path() {
            Some([
                w.checked_next_multiple_of(8)?,
                h.checked_next_multiple_of(8)?,
            ])
        } else {
            None
        }
    }

    // A full queue needs just one producer/consumer pair. Count padded
    // tiles as full, even on partial edges. Never depend on path survival.
    pub(super) fn plan_local_queue(
        &mut self,
        backend: crate::NativeBackend,
        layout: Layout,
        grid: [u32; 2],
        max_bytes: u32,
    ) -> Result<()> {
        // The level-zero sampler never uses a ray cone. Both passes must
        // use the same record layout, including when the viewport changes.
        let fixed =
            self.local_cone() && self.linear_repeat && self.masks == MaskSampling::SingleCutout;
        let vulkan = backend == crate::NativeBackend::Vulkan;
        if self.fused_surface_path() || self.restir_pt.is_some() {
            // Fused resampling emits no continuation, but the inline
            // cutout producer still needs its distance guides and sampler.
            self.fixed_level_queue =
                self.restir_pt.is_some() && fixed && (vulkan || self.film_single);
            self.local_rows = grid[1];
            return Ok(());
        }
        // A single color pass can consume the whole viewport. The larger
        // RR record benefits from two balanced bands on DX12 only. Keep
        // the same scratch cap, including padding in the last group.
        let full = self.local_single && (vulkan || self.linear_page);
        let half = backend == crate::NativeBackend::Dx12 && self.signals.distances();
        if fixed && !self.roulette && (full || half) {
            self.fixed_level_queue = true;
            let [cols, rows] = grid;
            let capacity =
                max_bytes.min(128 << 20) / self.local_stride(layout) / LOCAL_SIDE.pow(2) / cols;
            let band = if full { rows } else { rows.div_ceil(2) };
            if band > 9 && band <= capacity {
                self.local_rows = band;
                return Ok(());
            }
        }
        self.fixed_level_queue = fixed && (vulkan || self.film_single);
        self.local_rows = self.local_band_rows(layout, grid, max_bytes)?;
        Ok(())
    }

    // A short record can cover more rows without growing the old working
    // set. Only widen when the entire last dispatch will be useful.
    pub(super) fn local_band_rows(
        self,
        layout: Layout,
        [cols, rows]: [u32; 2],
        max_bytes: u32,
    ) -> Result<u32> {
        let stride = self.local_stride(layout);
        // Include auxiliary signals in the byte budget even on a sky-only
        // dispatch that divides evenly into wider bands.
        let capacity = (max_bytes / stride / LOCAL_SIDE.pow(2) / cols).min(9 * 256 / stride);
        if capacity == 0 {
            return Err(super::invalid(
                "one local path row exceeds the device buffer range",
            ));
        }
        if self.standard && layout.pages == 0 && !self.local_receiver() {
            for height in (10..=12).rev() {
                if height <= capacity && rows.is_multiple_of(height) {
                    return Ok(height);
                }
            }
        }
        Ok(rows.min(9).min(capacity))
    }

    // Keep in sync with local_continuation.hlsli. No half precision conversion.
    pub(super) fn local_stride(self, layout: Layout) -> u32 {
        if self.queues_cache_misses() {
            // Five 16-byte planes, including the full-precision RR split.
            return 80;
        }
        if self.local_cone() {
            debug_assert!(self.rough_base && !self.volume);
            if self.film_single {
                // Six float4 planes. A varying footprint needs one more
                // plane because it cannot lend its two slots to the split.
                return if self.fixed_level_queue { 96 } else { 112 };
            }
            if self.tile_record {
                return 52;
            }
            return if self.fixed_level_queue { 56 } else { 64 };
        }
        let medium = if self.volume && !self.open_only {
            // Standard materials still need IOR history but never free flight.
            let stack = if self.single_solid {
                16
            } else if self.standard {
                32
            } else {
                64
            };
            stack + 16 * u32::from(!self.standard)
        } else {
            0
        };
        // Fixed bilinear maps need neither the cone nor differentials.
        // Reconstruct position and normal from the committed triangle.
        64 + medium
            + if self.linear_maps {
                0
            } else if self.rough_base {
                16
            } else {
                80 * u32::from(layout.pages > 0 || !self.standard)
            }
            + 32 * u32::from(self.local_receiver())
            + if self.film_single {
                64
            } else {
                112 * u32::from(self.signals != Signals::Color || self.guided)
            }
            + 16 * u32::from(self.guided)
            + 64 * u32::from(self.spatial)
            + 16 * u32::from(self.vcm)
    }
}

pub(super) fn kernel(
    size: [u32; 2],
    layout: Layout,
    features: Features,
    pass: Pass,
) -> Result<ShaderPipeline> {
    let integrate = matches!(pass, Pass::Integrate | Pass::FrameSeed);
    if pass == Pass::FrameSeed && features.frame_cache.is_none() {
        return Err(super::invalid("seed dispatch requires frame cache"));
    }
    let shadow = pass == Pass::Shadow;
    let allocate = pass == Pass::Allocate;
    let emit = pass == Pass::Emit;
    let features = if shadow || emit || allocate {
        Features {
            standalone: false,
            filtered_path: false,
            fused_entry: None,
            dense_local: false,
            fixed_level_queue: false,
            vertex_fetch: VertexFetch::General,
            opaque: false,
            adaptive: allocate,
            compact: allocate && features.compact,
            vcm: features.vcm && emit,
            photons: false,
            signals: Signals::Color,
            local_rows: 0,
            local_single: false,
            wave: false,
            sorted: false,
            guided: false,
            optical: false,
            ..features
        }
    } else {
        features
    };
    let Features {
        surface_hits,
        raster_ids,
        inline_path,
        frame_cache,
        restir_pt,
        pt_shuffle,
        tile_record,
        filter,
        film,
        film_single,
        filtered_path,
        standalone,
        fused_entry,
        dense_local,
        fixed_level_queue,
        vertex_fetch,
        progressive,
        opaque,
        diffuse_only_transmission,
        adaptive,
        compact,
        blue,
        signals,
        guided,
        optical,
        rr_glass,
        volume,
        open_only,
        single_solid,
        standard,
        base_map_only,
        linear_maps,
        linear_repeat,
        linear_page,
        rough_base,
        white_specular,
        terminal_visibility,
        masks,
        area_only,
        ies_profiles,
        cdf_tree,
        stratified_sky,
        daylight,
        lights,
        roulette,
        wave,
        sorted,
        deferred,
        distant,
        single_sun,
        local_rows,
        local_single,
        clustered,
        spatial,
        punctual,
        vcm,
        photons,
    } = features;
    let local = local_rows != 0;
    let distance_suffix = pass == Pass::LocalResume && features.distance_suffix();
    // The seed has a different extent and owns no queue. The suffix
    // consumes accepted work only and must not look up the grid twice.
    let frame_cache = frame_cache.filter(|_| pass != Pass::LocalResume);
    let queued = features.uses_local_queue() && pass != Pass::FrameSeed;
    let miss_queue = queued && features.queues_cache_misses();
    let fused = fused_entry.is_some() && (integrate || miss_queue);
    let raygen = fused && fused_entry == Some(PathEntry::RayGeneration);
    if pass == Pass::LocalResume && !queued {
        return Err(super::invalid("Local resume requires a continuation queue"));
    }
    let optical = optical && !distance_suffix;
    let split = signals != Signals::Color;
    let mut inputs = vec![
        "emitters",
        "light_tree",
        "sky",
        "raw_data",
        "previous",
        if raster_ids {
            "raster_ids"
        } else {
            "primary_hits"
        },
    ];
    if blue {
        inputs.push("ti_mask");
    }
    if emit || photons {
        inputs.push("photon_grid");
    }
    if photons {
        inputs.push("photons");
    }
    if let Some(method) = filter {
        if !signals.distances() && queued {
            inputs.push("film_signals");
        }
        inputs.extend(method.radiance_inputs().iter().map(|&(_, name)| name));
        if signals.distances() {
            inputs.push("optical_guides");
        }
        if pass != Pass::LocalResume {
            inputs.extend(method.surface_inputs().iter().map(|&(_, name)| name));
        }
        debug_assert!(features.accepts_filter(method));
        if optical {
            inputs.extend(["prior_pose", "prior_secondary"]);
        } else if pass != Pass::LocalResume {
            inputs.push("prior_pose");
        }
    } else {
        if film_single && local {
            inputs.push("film_signals");
        } else if split {
            inputs.extend(["prior_signals", "feedback_out"]);
        }
        if signals == Signals::SharedDistances && integrate {
            inputs.extend(["surface_nr", "surface_base", "surface_f0"]);
        }
        if optical {
            inputs.extend(["prior_pose", "prior_secondary", "secondary_out"]);
        } else if restir_pt.is_some_and(|pt| pt.max_history > 0) {
            inputs.push("prior_pose");
        }
    }
    if guided {
        inputs.extend(["guide_out", "world_table", "fine_table"]);
    }
    if allocate {
        inputs.extend(["moments_in", "moment_hits", "cost_in"]);
    } else if adaptive {
        inputs.extend(["allocation", "moments_out", "cost_out"]);
    }
    if compact {
        if allocate {
            inputs.extend(["next_queue", "launch"]);
        } else {
            inputs.push("next_queue");
        }
    }
    if shadow {
        inputs.extend(["worklist", "path_state"]);
    }
    if wave {
        inputs.extend(["worklist", "next_queue", "launch", "path_state"]);
    }
    if frame_cache.is_some() {
        if !local
            || (queued && !miss_queue)
            || wave
            || compact
            || deferred
            || guided
            || photons
            || spatial
            || !integrate
        {
            return Err(super::invalid("incompatible frame cache consumer"));
        }
        inputs.push("frame_grid");
    }
    if restir_pt.is_some_and(|pt| pt.max_history > 0) {
        inputs.extend(["pt_prior", "pt_output"]);
    }
    if queued {
        inputs.extend(["path_state", "local_counts"]);
    }
    if spatial {
        inputs.push("feedback_out");
    }
    if sorted {
        inputs.push("direct_light");
    }
    layout.append_inputs(&mut inputs, true);
    let mut specialization = String::new();
    if optical && rr_glass {
        specialization.push_str("#define TI_RR_GLASS 1\n");
    }
    if let Some(pt) = restir_pt {
        use std::fmt::Write as _;
        writeln!(
            specialization,
            "#define TI_RESTIR_PT 1\n#define TI_PT_TEMPORAL {}\n#define TI_PT_SPATIAL {}\n#define TI_PT_UNIT_CONFIDENCE {}",
            u32::from(pt.max_history > 0),
            u32::from(pt.spatial_reuse),
            u32::from(pt.max_history <= 1)
        )
        .map_err(|_| super::invalid("path reuse specialization"))?;
        if pt_shuffle && pt.max_history > 0 && !raygen {
            specialization.push_str("#define TI_PT_SHUFFLE 1\n");
        }
    }
    if let Some(grid) = frame_cache {
        specialization.push_str("#define TI_FRAME_CACHE 1\n");
        if pass == Pass::FrameSeed {
            specialization.push_str("#define TI_FRAME_SEED 1\n");
        } else {
            specialization.push_str("#define TI_FRAME_SEED 0\n");
        }
        if let Some([x, y]) = grid.cell {
            // A uniform partition needs no per-lane integer divisions
            // beyond those the compiler can reduce to constant operations.
            use std::fmt::Write as _;
            writeln!(specialization, "#define TI_FRAME_CELL uint2({x}u,{y}u)")
                .map_err(|_| super::invalid("frame cell specialization"))?;
        }
    }
    if surface_hits {
        specialization.push_str("#define TI_SURFACE_HITS 1\n");
    }
    if inline_path {
        if deferred
            || raster_ids
            || punctual
            || !features.local_cone()
            || masks != MaskSampling::SingleCutout
            || !linear_repeat
            || !rough_base
            || !diffuse_only_transmission
            || (split && filter.is_none())
        {
            return Err(super::invalid("invalid Local camera consumer"));
        }
        specialization.push_str("#define TI_INLINE_PATH 1\n");
    }
    if raster_ids {
        if !deferred
            || clustered
            || spatial
            || (filter.is_none() && (split || !surface_hits || !local_single))
        {
            return Err(super::invalid("invalid inline raster consumer"));
        }
        specialization.push_str("#define TI_INLINE_PRIMARY 1\n");
    }
    if masks == MaskSampling::SingleCutout {
        specialization.push_str("#define TI_SINGLE_CUTOUT 1\n");
    }
    if masks.packed() {
        specialization.push_str("#define TI_PACKED_TAPS 1\n");
    }
    if masks == MaskSampling::CornerRepeat || masks.packed() {
        specialization.push_str("#define TI_PATTERNED_UV 1\n");
    }
    if masks != MaskSampling::General {
        specialization.push_str("#define TI_REPEAT_BILINEAR 1\n");
    }
    if standard {
        specialization.push_str("#define TI_STANDARD 1\n");
    }
    if open_only {
        specialization.push_str("#define TI_OPEN_ONLY 1\n");
    }
    if linear_maps {
        specialization.push_str("#define TI_LINEAR_MAPS 1\n");
    }
    if standard || base_map_only || linear_maps {
        specialization.push_str("#define FIXED_MATERIAL 1\n");
    }
    if local && features.local_cone() {
        specialization.push_str("#define TI_LOCAL_CONE 1\n");
        if fixed_level_queue {
            specialization.push_str("#define TI_LOCAL_FIXED 1\n");
        }
    }
    if terminal_visibility {
        specialization.push_str("#define TI_TERMINAL_VISIBILITY 1\n");
    }
    if rough_base {
        specialization.push_str("#define TI_ROUGH_BASE 1\n");
    }
    if white_specular && local {
        specialization.push_str("#define TI_WHITE_SPECULAR 1\n");
    }
    if base_map_only {
        specialization.push_str("#define TI_BASE_MAP_ONLY 1\n");
    }
    if linear_page {
        specialization.push_str("#define TI_LINEAR_PAGE 1\n");
    }
    if linear_repeat {
        specialization.push_str("#define TI_LINEAR_REPEAT 1\n");
    }
    if standalone {
        specialization.push_str("#define TI_STANDALONE 1\n");
    }
    if dense_local {
        specialization.push_str("#define TI_DENSE_LOCAL 1\n");
    }
    if progressive {
        specialization.push_str("#define TI_PROGRESSIVE 1\n");
    }
    if film {
        specialization.push_str("#define TI_HYBRID_FILM 1\n");
    }
    if film_single && local {
        specialization.push_str("#define TI_FILM_SINGLE 1\n#define feedback_out film_signals\n");
    }
    if filtered_path {
        specialization.push_str("#define TI_FILTERED_PATH 1\n");
    }
    if fused {
        specialization.push_str("#define TI_FUSED_LOCAL 1\n");
    }
    let distant_path = integrate && features.distant_path();
    if distant_path {
        specialization.push_str("#define TI_DISTANT_PATH 1\n");
        // The fused RR camera already owns both MIS inputs. Carrying the
        // miss around its loop avoids duplicating the sky evaluation.
        if cfg!(feature = "dx12") && !fused {
            specialization.push_str("#define TI_DIRECT_ESCAPE 1\n");
        }
    }
    // The separate-camera compute entry exposes the same linear signals
    // as the general integrator. It needs the same dot and lerp order.
    // Only the fused filter owns the camera and its full FP32 math path.
    if fused || (cfg!(feature = "dx12") && distant_path && filter.is_some()) {
        specialization.push_str(include_str!(
            "../../../../shaders/sampling/scene/ordered_math.hlsli"
        ));
    }
    // The DXIL split producer, like RR, publishes the primary guides before
    // queueing the first indirect hit. Keep full diffuse/specular outputs.
    let dx_cutout = cfg!(feature = "dx12") && queued && features.single_cutout_path();
    let split_primary = dx_cutout && signals == Signals::Split;
    if dx_cutout && signals == Signals::Color {
        specialization.push_str("#define TI_LOCAL_SUN_COLOR 1\n");
    }
    if split_primary {
        specialization.push_str("#define TI_LOCAL_SUN_SPLIT 1\n");
    }
    if features.distance_suffix() || split_primary {
        specialization
            .push_str("#define TI_LOCAL_GUIDES 1\n#define TI_GUIDE_SUFFIX TI_LOCAL_RESUME\n");
    }
    if let Some(method) = filter {
        specialization.push_str("#define TI_FILTER_OUTPUT 1\n");
        if pass == Pass::LocalResume {
            specialization.push_str("#define TI_FILTER_SUFFIX 1\n");
        }
        match method {
            super::RayFilter::RayReconstruction(_) => {
                specialization.push_str("#define TI_RR_OUTPUT 1\n");
                // Only the full-frame camera dispatch owns a dense grid of 8x8 groups.
                if fused
                    && !raygen
                    && distant_path
                    && !queued
                    && frame_cache.is_none()
                    && restir_pt.is_none()
                {
                    specialization.push_str("#define TI_DENSE_RR_COMPUTE 1\n");
                }
            }
            super::RayFilter::Reblur => specialization.push_str("#define TI_NRD_OUTPUT 1\n"),
            super::RayFilter::Relax => {
                specialization.push_str("#define TI_NRD_OUTPUT 1\n#define RELAX 1\n");
            }
        }
    }
    if miss_queue {
        specialization.push_str("#define TI_CACHE_QUEUE 1\n");
    }
    if tile_record && queued {
        specialization.push_str("#define TI_TILE_RECORD 1\n");
    }
    if signals == Signals::SharedDistances {
        specialization.push_str("#define TI_SHARED_GUIDES 1\n");
    }
    if signals.distances() {
        specialization.push_str("#define TI_DISTANCE_GUIDES 1\n");
    }
    if signals == Signals::Coverage {
        specialization.push_str("#define TI_COVERAGE 1\n");
    }
    if opaque {
        specialization.push_str("#define TI_NO_TRANSMISSION 1\n");
    }
    if diffuse_only_transmission {
        specialization.push_str("#define TI_NO_GLASS 1\n");
    }
    if vertex_fetch != VertexFetch::General {
        specialization.push_str("#define TI_UNIFORM_POSE_STRIDE 1\n");
    }
    if single_sun {
        specialization.push_str("#define TI_SINGLE_SUN 1\n");
    }
    if vertex_fetch == VertexFetch::Rigid32
        && frame_cache.is_none()
        && restir_pt.is_none()
        && masks != MaskSampling::SingleCutout
        && matches!(filter, Some(super::RayFilter::RayReconstruction(_)))
        && distant_path
    {
        specialization.push_str("#define TI_RIGID_VERTEX 1\n");
    }
    if single_sun || vertex_fetch != VertexFetch::General {
        specialization.push_str("#define TI_BASIC_VERTEX 1\n");
    }
    if ies_profiles {
        specialization.push_str("#define TI_CONNECTION_PROFILE 1\n");
    }
    if distant {
        specialization.push_str("#define TI_DISTANT 1\n");
    }
    if lights == LightSelection::ProjectedSky {
        specialization.push_str("#define TI_PROJECTED_SKY 1\n");
    }
    if lights == LightSelection::Pair {
        specialization.push_str("#define TI_LIGHT_PAIR 1\n");
    }
    if stratified_sky && integrate {
        specialization.push_str("#define TI_STRATIFIED_SKY 1\n");
    }
    if daylight && integrate {
        specialization.push_str("#define TI_DAYLIGHT 1\n");
    }
    if cdf_tree {
        specialization.push_str("#define TI_CDF_TREE 1\n");
    }
    let header = resident::routed_prelude(
        ROUTES,
        &format!(
            "{}#define TI_LOCAL {}\n#define TI_LOCAL_SINGLE {}\n#define TI_LOCAL_RESUME {}\n#define TI_LOCAL_SIDE {}u\n#define TI_ROULETTE {}\n#define TI_SINGLE_SOLID {}\n#define TI_AREA_ONLY {}\n#define TI_SINGLE_LIGHT {}\n#define TI_SKY_ONLY {}\n#define TI_DEFERRED {}\n#define TI_CLUSTERED {}\n#define TI_SPATIAL {}\n#define TI_PUNCTUAL {}\n#define TI_COMPACT {}\n#define TI_VCM {}\n#define TI_ALLOCATE {}\n#define TI_VARIANCE {}\n#define TI_SHADOW_ONLY {}\n#define TI_EMIT {}\n#define TI_PHOTONS {}\n#define TI_BLUE_PATH {}\n#define TI_SORTED {}\n#define TI_GUIDING {}\n#define TI_OPTICAL {}\n#define TI_WAVEFRONT {}\n#define TI_PREFIX 4\n#define TI_INTEGRATE 1\n#define TI_NO_MAPS {}\n#define TI_SURFACE_ONLY {}\n#define TI_SIGNALS {}\n{}\n{}\n{}\n{}\n{}",
            specialization,
            u32::from(queued),
            u32::from(local_single),
            u32::from(pass == Pass::LocalResume),
            LOCAL_SIDE,
            // One seed can supply many receivers. Keep its complete suffix.
            // A cache hit exits before roulette, and misses continue as usual.
            u32::from(roulette && pass != Pass::FrameSeed),
            u32::from(single_solid),
            u32::from(area_only),
            u32::from(matches!(
                lights,
                LightSelection::AtMostOne | LightSelection::SkyOnly
            )),
            u32::from(lights == LightSelection::SkyOnly),
            u32::from(deferred),
            u32::from(clustered),
            u32::from(spatial),
            u32::from(punctual),
            u32::from(compact),
            u32::from(vcm),
            u32::from(allocate),
            u32::from(adaptive),
            u32::from(shadow),
            u32::from(emit),
            u32::from((photons && !vcm) || emit),
            u32::from(blue),
            u32::from(sorted),
            u32::from(guided),
            u32::from(optical),
            u32::from(wave),
            u32::from(layout.pages == 0),
            u32::from(!volume),
            u32::from(split),
            super::QUERY,
            super::material::PATH_SURFACE,
            super::light_tree::ADDRESS,
            super::paths::PATH_LIBRARY,
            concat!(
                "\n#if TI_WAVEFRONT || TI_SHADOW_ONLY || TI_COMPACT\n",
                include_str!("../../../../shaders/sampling/scene/pixel_queue.hlsli"),
                "\n#endif\n",
                include_str!("../../../../shaders/sampling/scene/allocation_math.hlsli"),
                include_str!("../../../../shaders/sampling/scene/allocation.hlsli"),
                include_str!("../../../../shaders/sampling/scene/response.hlsli"),
                include_str!("../../../../shaders/sampling/scene/medium_transport.hlsli"),
                "\n#if TI_CONNECTION_PROFILE\n",
                include_str!("../../../../shaders/sampling/scene/photometry.hlsli"),
                "\n#endif\n",
                include_str!("../../../../shaders/sampling/scene/connections.hlsli"),
                "\n#if TI_RESTIR_PT\n",
                include_str!("../../../../shaders/sampling/scene/pt_reservoir.hlsli"),
                "\n#endif\n",
                include_str!("../../../../shaders/sampling/scene/signals.hlsli"),
                "\n#if TI_FILTER_OUTPUT\n",
                include_str!("../../../../shaders/sampling/scene/filter_encode.hlsli"),
                include_str!("../../../../shaders/sampling/scene/filter_output.hlsli"),
                "\n#endif\n",
                include_str!("../../../../shaders/sampling/scene/vcm.hlsli"),
                include_str!("../../../../shaders/sampling/scene/photon.hlsli"),
                include_str!("../../../../shaders/sampling/scene/world_key.hlsli"),
                include_str!("../../../../shaders/sampling/scene/guiding.hlsli"),
                include_str!("../../../../shaders/sampling/scene/motion.hlsli"),
                include_str!("../../../../shaders/sampling/scene/secondary.hlsli"),
                "\n#if TI_WAVEFRONT || TI_SHADOW_ONLY\n",
                include_str!("../../../../shaders/sampling/scene/path_queue.hlsli"),
                "\n#endif\n",
                include_str!("../../../../shaders/sampling/scene/continuation.hlsli"),
                include_str!("../../../../shaders/sampling/scene/local_continuation.hlsli"),
                "\n#if !TI_EMIT\n",
                include_str!("../../../../shaders/sampling/scene/deferred.hlsli"),
                "\n#if TI_INLINE_PRIMARY && !TI_LOCAL_RESUME\n",
                include_str!("../../../../shaders/sampling/scene/raster.hlsli"),
                "\n#endif\n",
                "\n#if TI_FRAME_CACHE\n",
                include_str!("../../../../shaders/sampling/scene/frame_cache.hlsli"),
                "\n#endif\n",
                include_str!("../../../../shaders/sampling/scene/reference.hlsli"),
                "\n#if TI_RESTIR_PT\n",
                include_str!("../../../../shaders/sampling/scene/pt_reuse.hlsli"),
                "\n#endif\n",
                "\n#endif\n"
            )
        ),
    );
    let pipeline = lighting_kernel(
        if queued {
            features.local_size(size)
        } else if allocate {
            [size[0].div_ceil(2), size[1]]
        } else {
            size
        },
        &inputs,
        &header,
        if raygen {
            Launch::RayGeneration
        } else {
            Launch::Compute("")
        },
        if allocate {
            "p.x*=2u; if(all(p<settings.region.xy)){ti_allocate(p);} }"
        } else if emit {
            "if(all(p<settings.region.xy)){float4 v=ti_emit_photon(p);TI_STORE(p,v);} }"
        } else if shadow {
            include_str!("../../../../shaders/sampling/scene/shadow_dispatch.hlsli")
        } else {
            include_str!("../../../../shaders/sampling/scene/reference_dispatch.hlsli")
        },
        layout,
    )?;
    // On Vulkan the integrated single-volume megakernel can fault as a
    // shader object after a palette change. Use a compute pipeline for
    // the same SPIR-V. Local and Deferred use different entry bodies.
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    let shader_object = standalone && (local || deferred || !single_solid);
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    if shader_object || raygen {
        let mut pipeline = pipeline;
        for step in std::rc::Rc::make_mut(&mut pipeline.passes) {
            if let crate::shared::shader::ShaderKernelCode::Source { execution, .. } =
                &mut step.kernel.code
            {
                use crate::native::runtime::program_shader::KernelExecution;
                *execution = if raygen {
                    KernelExecution::RayGeneration
                } else {
                    KernelExecution::ShaderObject
                };
            }
        }
        return Ok(pipeline);
    }
    Ok(pipeline)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{NativeBackend, NativeContext, NativeContextOptions};

    fn context() -> Option<NativeContext> {
        let api = if cfg!(feature = "dx12") {
            NativeBackend::Dx12
        } else if cfg!(feature = "vulkan") {
            NativeBackend::Vulkan
        } else {
            return None;
        };
        Some(NativeContext::new(api, &NativeContextOptions::default()).unwrap())
    }

    fn full_features() -> Features {
        Features {
            surface_hits: false,
            raster_ids: false,
            inline_path: false,
            frame_cache: None,
            restir_pt: None,
            pt_shuffle: false,
            tile_record: false,
            filter: None,
            film: false,
            film_single: false,
            filtered_path: false,
            adaptive: true,
            compact: false,
            blue: false,
            optical: true,
            rr_glass: false,
            guided: true,
            signals: Signals::Split,
            volume: true,
            open_only: false,
            single_solid: false,
            standalone: false,
            fused_entry: None,
            dense_local: false,
            fixed_level_queue: false,
            vertex_fetch: VertexFetch::General,
            progressive: true,
            opaque: false,
            diffuse_only_transmission: false,
            distant: false,
            single_sun: false,
            standard: false,
            base_map_only: false,
            linear_maps: false,
            linear_repeat: false,
            linear_page: false,
            rough_base: false,
            white_specular: false,
            terminal_visibility: false,
            masks: MaskSampling::General,
            area_only: false,
            ies_profiles: false,
            cdf_tree: false,
            stratified_sky: false,
            daylight: false,
            lights: LightSelection::Tree,
            roulette: false,
            wave: false,
            sorted: false,
            deferred: false,
            local_rows: 0,
            local_single: false,
            clustered: false,
            spatial: false,
            punctual: false,
            photons: true,
            vcm: false,
        }
    }

    fn cutout_fixture(api: NativeBackend, signals: Signals, size: [u32; 2]) -> (Layout, Features) {
        let layout = Layout {
            meshes: 4,
            clustered: false,
            grouped: false,
            masks: 1,
            pages: 1,
            opacity: true,
        };
        let mut f = Features {
            signals,
            optical: signals == Signals::SharedDistances,
            local_single: signals == Signals::Color,
            punctual: signals == Signals::Color,
            film_single: signals != Signals::Color,
            linear_page: api == NativeBackend::Dx12,
            adaptive: false,
            guided: false,
            volume: false,
            photons: false,
            standard: true,
            base_map_only: true,
            progressive: false,
            rough_base: true,
            linear_repeat: true,
            masks: MaskSampling::SingleCutout,
            lights: LightSelection::Pair,
            single_sun: true,
            distant: true,
            deferred: true,
            terminal_visibility: true,
            diffuse_only_transmission: true,
            ..full_features()
        };
        f.plan_local_queue(api, layout, local_grid(size), u32::MAX)
            .unwrap();
        (layout, f)
    }

    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    // Run the actual shader helpers. A constant test camera exposes the
    // two footprint inequalities without relying on a particular BSDF draw.
    fn pt_fixture(ctx: &NativeContext, shuffle: bool, body: &str) -> Vec<[f32; 4]> {
        let d = super::super::super::SamplingDevice::new(ctx);
        let size = [64, 16];
        let header = format!(
            "#define TI_PT_SHUFFLE {}\n{}\n{}",
            u32::from(shuffle),
            r"
            #undef TI_RAW
            #define TI_RAW(i) uint4((i)==0u,1u,0u,0u)
            #define TI_TERMINAL_VISIBILITY 1
            struct TiHit { float3 normal; float t; uint obj,prim; float2 uv; };
            struct TiScatter { float pdf; uint delta; };
            struct TiLobes { float2 alpha; };
            struct TestRay { float3 direction; float density; };
            struct TiConnection { TestRay ray; uint key; float mass; };
            // TI_SCENE_FUNCTIONS
            ",
            include_str!("../../../../shaders/sampling/scene/pt_reservoir.hlsli"),
        );
        let k = resident::build(size, &[], &header, "", body).unwrap();
        let image = resident::texture(&d, size).unwrap();
        let mut params = resident::params(size);
        params[0][2] = 3;
        resident::step(&d, &k, &params, &[], &image)
            .unwrap()
            .wait()
            .unwrap();
        let result = d.read_f32(&image).unwrap();
        ctx.check_validation().unwrap();
        result
    }

    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    #[test]
    fn restir_pt_pairs_cross_tiles_and_never_wrap_at_the_viewport() {
        let Some(ctx) = context() else { return };
        let points = pt_fixture(
            &ctx,
            false,
            r"
            uint2 q=p;
            uint2 pair=ti_pt_pair(q,uint2(61,13),19u,42u);
            TI_STORE(p,float4(q,pair)); }
        ",
        );
        let mut seen = [false; 64 * 16];
        let mut cross = false;
        for (i, &[x, y, lane, other]) in points.iter().enumerate() {
            let id = x as usize + y as usize * 64;
            assert!(!std::mem::replace(&mut seen[id], true));
            assert_eq!(lane as usize, (i & 7) + 8 * (i / 64 & 7));
            let j = (i & !(7 + 7 * 64)) + (other as usize & 7) + (other as usize / 8) * 64;
            let [u, v, back, peer] = points[j];
            assert_eq!([back, peer], [other, lane]);
            assert!((x - u).abs() <= 7. && (y - v).abs() <= 7.);
            if x < 61. && y < 13. && u < 61. && v < 13. {
                cross |= (x as usize / 8, y as usize / 8) != (u as usize / 8, v as usize / 8);
            }
        }
        assert!(cross);
    }

    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    #[test]
    fn restir_pt_reconnects_the_first_invertible_edge_or_light() {
        let Some(ctx) = context() else { return };
        let results = pt_fixture(
            &ctx,
            false,
            r"
            TiPtSurface s=(TiPtSurface)0;
            s.position=float3(0,0,10);
            s.view=s.normal=float3(0,0,-1);
            TiHit h=(TiHit)0;
            h.normal=s.normal; h.t=1; h.obj=4; h.prim=9;
            TiLobes l=(TiLobes)0; l.alpha=0.5f;
            TiScatter scatter=(TiScatter)0; scatter.pdf=1;
            TiPtEdge e=ti_pt_edge(s.normal,l,scatter);
            TiPtLink a=(TiPtLink)0;
            float3 plane=s.normal*2;
            // A unit edge here allows a PDF up to about 3.98 in either direction.
            a=ti_pt_link(a,s,h,e,4.f,plane,s.view,1);
            e.pdf=4.f;
            a=ti_pt_link(a,s,h,e,1.f,plane,s.view,2);
            scatter.delta=1;
            a=ti_pt_link(a,s,h,ti_pt_edge(s.normal,l,scatter),1.f,plane,s.view,3);
            e.pdf=1.f;
            a=ti_pt_link(a,s,h,e,1.f,plane,s.view,4);
            h.obj=5;
            a=ti_pt_link(a,s,h,e,1.f,plane,s.view,5);
            TiConnection c=(TiConnection)0;
            c.mass=0.5f;c.key=1u;
            TiPtLink lamp=ti_pt_light((TiPtLink)0,c);
            c.key=2u;c.ray.direction=float3(0,-0.8f,0.6f);c.ray.density=0.25f;
            TiPtLink sky=ti_pt_light((TiPtLink)0,c);
            a=ti_pt_light(a,c);
            bool kept=all(ti_pt_dir(sky)==c.ray.direction) && lamp.face.x==1u;
            TI_STORE(p,p.x==0u?float4(a.depth,a.face.x,a.face.y,a.density):
                float4(lamp.depth,sky.depth,kept?lamp.density:0,sky.density)); }
        ",
        );
        assert_eq!(results[0], [4., 4., 9., 2.]);
        assert_eq!(results[1], [63., 62., 0.5, 0.125]);
    }

    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    #[test]
    fn restir_pt_inverse_jobs_return_once_to_their_owner() {
        let Some(ctx) = context() else { return };
        if !ctx.adapter.supports_compute_shuffle() {
            return;
        }
        let results = pt_fixture(
            &ctx,
            true,
            r"
            uint id=ti_pt_index(p)+1u;
            uint jobs=ti_pcg(id)&7u;
            // Force both idle workers and saturated producers in one group.
            if(p.x<8u)jobs=(WaveGetLaneIndex()&1u)!=0u?7u:0u;
            uint before=jobs;
            TiPtDraw owner=(TiPtDraw)0;
            owner.source=id;owner.frame=id+1u;owner.event=id+2u;
            owner.link.depth=id+3u;owner.link.face=uint2(id+4u,id+5u);
            owner.link.uv=float2(id+6u,id+7u);owner.link.density=float(id+8u);
            uint result_lane;
            uint src=ti_pt_assign(jobs,result_lane);
            TiPtDraw remote=ti_pt_inverse(owner,src);
            float sum=remote.source+remote.frame+remote.event+remote.link.depth+
                remote.link.face.x+remote.link.face.y+remote.link.uv.x+remote.link.uv.y+remote.link.density;
            float answer=ti_pt_collect((jobs&1u)!=0u?sum:0,result_lane,(before&1u)!=0u);
            TI_STORE(p,float4(answer,before,jobs,WaveGetLaneCount())); }
        ",
        );
        let mut moved = 0;
        let mut balance = 0;
        for (idx, &[sum, before, after, width]) in results.iter().enumerate() {
            let a = before as i32;
            let b = after as i32;
            assert_eq!(a & 6, b & 6);
            assert_eq!(
                sum,
                if a & 1 == 1 {
                    (9 * (idx + 1) + 36) as f32
                } else {
                    0.
                }
            );
            moved += i32::from(a != b);
            balance += (a & 1) - (b & 1);
            if width != 32. {
                assert_eq!(a, b);
            }
        }
        assert_eq!(balance, 0);
        if results[0][3] == 32. {
            assert!(moved >= 128);
        }
    }

    #[test]
    fn restir_pt_preserves_inline_cutout_guide_layout_without_scratch() {
        use super::super::{RayFilter, RayModel, RestirPtEnhanced};
        let api = if cfg!(feature = "dx12") {
            NativeBackend::Dx12
        } else {
            NativeBackend::Vulkan
        };
        let size = [135, 101];
        for signals in [Signals::SharedDistances, Signals::Split, Signals::Color] {
            let (layout, mut f) = cutout_fixture(api, signals, size);
            f.deferred = false;
            f.punctual = false;
            f.inline_path = true;
            f.roulette = true;
            f.cdf_tree = true;
            f.stratified_sky = true;
            f.restir_pt = Some(RestirPtEnhanced::default());
            f.fixed_level_queue = false;
            f.local_rows = 0;
            f.plan_local_queue(api, layout, local_grid(size), u32::MAX)
                .unwrap();
            assert!(!f.uses_local_queue());
            if signals == Signals::SharedDistances {
                assert!(f.can_split_daylight());
                assert!(f.accepts_filter(RayFilter::RayReconstruction(RayModel::F)));
            } else if signals == Signals::Split {
                assert!(f.accepts_filter(RayFilter::Reblur));
            }
        }
    }

    #[test]
    fn filtered_path_keeps_unsupported_draws_and_medium_stacks_out_of_fusion() {
        use super::super::{PathSampling, TransportMode, TransportSettings};
        let layout = Layout {
            meshes: 2,
            clustered: false,
            grouped: false,
            masks: 0,
            pages: 0,
            opacity: false,
        };
        let base = Features {
            adaptive: false,
            photons: false,
            guided: false,
            standard: true,
            volume: false,
            progressive: false,
            ..full_features()
        };
        let draw = TransportSettings::default();
        let fixed = PathSampling::Stratified;
        let grid = local_grid([1919, 1079]);
        let plan = |mut f: Features, layout, settings, sampling, branches| {
            f.plan_filtered_path(layout, settings, sampling, branches);
            f
        };
        let mut surface = plan(base, layout, draw, fixed, 1);
        assert!(surface.film_single && surface.progressive && surface.filtered_path);
        // No scratch is needed, even when one row would exceed the device limit.
        surface
            .plan_local_queue(NativeBackend::Dx12, layout, grid, 1)
            .unwrap();
        assert!(!surface.uses_local_queue());
        assert_eq!(surface.local_rows, grid[1]);
        let single_page = Layout { pages: 1, ..layout };
        let mapped = Features {
            linear_repeat: true,
            terminal_visibility: true,
            base_map_only: true,
            ..base
        };
        let mut fixed_map = plan(mapped, single_page, draw, fixed, 1);
        fixed_map
            .plan_local_queue(NativeBackend::Dx12, single_page, grid, 1)
            .unwrap();
        assert!(fixed_map.filtered_path && !fixed_map.uses_local_queue());
        for excluded in [
            Features {
                volume: true,
                ..mapped
            },
            Features {
                linear_repeat: false,
                ..mapped
            },
            Features {
                terminal_visibility: false,
                ..mapped
            },
        ] {
            assert!(!plan(excluded, single_page, draw, fixed, 1).filtered_path);
        }
        let mut glass = plan(
            Features {
                volume: true,
                ..base
            },
            layout,
            draw,
            fixed,
            1,
        );
        glass
            .plan_local_queue(NativeBackend::Dx12, layout, grid, u32::MAX)
            .unwrap();
        assert!(glass.film_single && glass.uses_local_queue());
        let mut multi = draw;
        multi.rays.samples = 2;
        for excluded in [
            plan(base, layout, multi, fixed, 1),
            plan(base, Layout { pages: 1, ..layout }, draw, fixed, 1),
            plan(
                base,
                layout,
                TransportSettings {
                    mode: TransportMode::Hybrid,
                    ..draw
                },
                fixed,
                1,
            ),
            plan(base, layout, draw, PathSampling::Independent, 1),
            plan(base, layout, draw, fixed, 2),
            plan(
                Features {
                    guided: true,
                    ..base
                },
                layout,
                draw,
                fixed,
                1,
            ),
            plan(
                Features {
                    optical: false,
                    ..base
                },
                layout,
                draw,
                fixed,
                1,
            ),
        ] {
            assert!(!excluded.filtered_path && !excluded.film_single && !excluded.progressive);
        }
    }

    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    #[test]
    fn filtered_path_distant_lights_preserve_optical_outputs_without_a_queue() {
        use super::super::{PathSampling, TransportSettings};
        use crate::native::runtime::program_shader::{dxc, pipeline};
        let size = [1919, 1079];
        let layout = Layout {
            meshes: 2,
            clustered: false,
            grouped: false,
            masks: 0,
            pages: 1,
            opacity: false,
        };
        let mut f = Features {
            adaptive: false,
            guided: false,
            photons: false,
            standard: true,
            volume: false,
            distant: true,
            base_map_only: true,
            linear_repeat: true,
            terminal_visibility: true,
            ..full_features()
        };
        f.plan_filtered_path(
            layout,
            TransportSettings::default(),
            PathSampling::Stratified,
            1,
        );
        assert!(f.filtered_path);
        let backend = if cfg!(feature = "dx12") {
            NativeBackend::Dx12
        } else {
            NativeBackend::Vulkan
        };
        f.plan_local_queue(backend, layout, local_grid(size), u32::MAX)
            .unwrap();
        assert!(!f.uses_local_queue());
        #[cfg(feature = "vulkan")]
        {
            assert_eq!(f.inline_ray_grid(size), Some([1920, 1080]));
            assert_eq!(f.inline_ray_grid([u32::MAX, 1]), None);
            for other in [
                Features {
                    distant: false,
                    ..f
                },
                Features {
                    terminal_visibility: false,
                    ..f
                },
                Features {
                    linear_repeat: false,
                    ..f
                },
                Features { volume: true, ..f },
                Features {
                    filtered_path: false,
                    ..f
                },
            ] {
                assert_eq!(other.inline_ray_grid(size), None);
            }
        }
        for &ray_generation in if cfg!(feature = "vulkan") {
            &[false, true][..]
        } else {
            &[false][..]
        } {
            f.fused_entry = ray_generation.then_some(PathEntry::RayGeneration);
            let program = kernel(size, layout, f, Pass::Integrate).unwrap();
            let mut batch = crate::native::runtime::compute::ComputeBatch::new();
            pipeline::prewarm(&mut batch, &program, false);
            let crate::shared::shader::ShaderKernelCode::Source { native, .. } =
                &program.passes[0].kernel.code
            else {
                unreachable!()
            };
            let src = native.get().unwrap();
            let has = |name| src.interface_bindings.iter().any(|b| b.name == name);
            assert!(has("film_signals") && has("prior_pose") && has("secondary_out"));
            assert!(!has("path_state") && !has("local_counts"));
            let text = src.text(false).unwrap();
            assert_eq!(text.contains("DispatchRaysIndex().xy"), ray_generation);
            assert!(text.contains("#define TI_DISTANT_PATH 1"));
            assert_eq!(text.contains("#define TI_ORDERED_MATH 1"), ray_generation);
            assert_eq!(
                text.contains("#define TI_DIRECT_ESCAPE 1"),
                backend == NativeBackend::Dx12
            );
            let target = if backend == NativeBackend::Dx12 && !ray_generation {
                "dxil"
            } else {
                "spirv"
            };
            dxc::compile_batch(&[src], target).unwrap();
        }
    }

    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    #[test]
    fn filtered_path_projected_sky_requires_matching_proposals() {
        use super::super::{RayFilter, RayModel};
        let f = Features {
            filter: Some(RayFilter::RayReconstruction(RayModel::F)),
            filtered_path: true,
            standard: true,
            volume: false,
            base_map_only: true,
            linear_repeat: true,
            terminal_visibility: true,
            distant: true,
            ..full_features()
        };
        let uniform = Some([1, 1, 0, 0]);
        assert!(f.can_project_sky(true, 2, uniform));
        assert!(!f.can_project_sky(false, 2, uniform));
        assert!(!f.can_project_sky(true, 1, uniform));
        assert!(!f.can_project_sky(true, 3, uniform));
        assert!(!f.can_project_sky(true, 2, None));
        assert!(!f.can_project_sky(true, 2, Some([2, 1, 0, 0])));
        assert!(!f.can_project_sky(true, 2, Some([1, 2, 0, 0])));
        for other in [
            Features {
                distant: false,
                ..f
            },
            Features { volume: true, ..f },
            Features {
                filtered_path: false,
                ..f
            },
            Features {
                filter: Some(RayFilter::Reblur),
                ..f
            },
            Features { filter: None, ..f },
        ] {
            assert!(!other.can_project_sky(true, 2, uniform));
        }
    }

    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    #[test]
    fn filtered_path_distant_lights_write_rr_without_an_intermediate_atlas() {
        use super::super::radiance::SeedGrid;
        for entry in [PathEntry::default(), PathEntry::RayGeneration] {
            check_surface_rr(None, entry);
            check_surface_rr(
                Some(SeedGrid {
                    extent: [480, 270],
                    cell: None,
                }),
                entry,
            );
        }
    }

    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    fn check_surface_rr(cache: Option<super::super::radiance::SeedGrid>, entry: PathEntry) {
        use super::super::{PathSampling, RayFilter, RayModel, TransportSettings};
        use crate::native::runtime::program_shader::{dxc, pipeline};
        let layout = Layout {
            meshes: 2,
            clustered: false,
            grouped: true,
            masks: 0,
            pages: 1,
            opacity: false,
        };
        let mut f = Features {
            frame_cache: cache,
            roulette: cache.is_some(),
            adaptive: false,
            guided: false,
            photons: false,
            standard: true,
            volume: false,
            distant: true,
            base_map_only: true,
            linear_repeat: true,
            terminal_visibility: true,
            ..full_features()
        };
        let size = [1919, 1079];
        let backend = if cfg!(feature = "dx12") {
            NativeBackend::Dx12
        } else {
            NativeBackend::Vulkan
        };
        f.plan_filtered_path(
            layout,
            TransportSettings::default(),
            PathSampling::Stratified,
            1,
        );
        f.plan_local_queue(backend, layout, local_grid(size), u32::MAX)
            .unwrap();
        let method = RayFilter::RayReconstruction(RayModel::F);
        assert!(!f.accepts_filter(method));
        f.signals = Signals::SharedDistances;
        for api in [NativeBackend::Dx12, NativeBackend::Vulkan] {
            assert_eq!(f.fused_grid(api, Some(method), size), Some([1920, 1080]));
        }
        assert_eq!(f.fused_grid(NativeBackend::Dx12, None, size), None);
        assert_eq!(
            f.fused_grid(NativeBackend::Dx12, Some(RayFilter::Reblur), size),
            None
        );
        f.fused_entry = f.fused_grid(backend, Some(method), size).map(|_| entry);
        assert!(f.accepts_filter(method));
        assert!(!f.accepts_filter(RayFilter::Reblur));
        for other in [
            Features {
                optical: false,
                ..f
            },
            Features { volume: true, ..f },
            Features {
                terminal_visibility: false,
                ..f
            },
            Features {
                filtered_path: false,
                ..f
            },
        ] {
            assert!(!other.accepts_filter(method));
        }
        f.filter = Some(method);
        let projected = f.can_project_sky(true, 2, Some([1, 1, 0, 0]));
        assert_eq!(projected, cache.is_none());
        if projected {
            f.lights = LightSelection::ProjectedSky;
        }
        f.vertex_fetch = if cache.is_none() {
            VertexFetch::Rigid32
        } else {
            VertexFetch::Mixed32
        };
        let mut sources = vec![];
        for pass in [Pass::Integrate, Pass::FrameSeed] {
            let extent = match (pass, cache) {
                (Pass::FrameSeed, None) => continue,
                (Pass::FrameSeed, Some(grid)) => grid.extent,
                _ => size,
            };
            let program = kernel(extent, layout, f, pass).unwrap();
            let mut batch = crate::native::runtime::compute::ComputeBatch::new();
            pipeline::prewarm(&mut batch, &program, false);
            let crate::shared::shader::ShaderKernelCode::Source { native, .. } =
                &program.passes[0].kernel.code
            else {
                unreachable!()
            };
            let src = native.get().unwrap();
            let text = src.text(false).unwrap();
            assert_eq!(text.contains("#define TI_PROJECTED_SKY 1"), projected);
            // The optional cache seed is also a full inline integration.
            use crate::native::runtime::program_shader::KernelExecution;
            let raygen = entry == PathEntry::RayGeneration;
            assert_eq!(text.contains("SV_DispatchThreadID"), !raygen);
            assert_eq!(text.contains("DispatchRaysIndex"), raygen);
            assert!(text.contains("#define TI_FUSED_LOCAL 1"));
            assert_eq!(
                text.contains("#define TI_DENSE_RR_COMPUTE 1"),
                !raygen && cache.is_none()
            );
            assert!(text.contains("#define TI_ORDERED_MATH 1"));
            assert!(!text.contains("#define TI_CONNECTION_PROFILE 1"));
            assert_eq!(
                src.execution,
                if raygen {
                    KernelExecution::RayGeneration
                } else {
                    KernelExecution::Compute
                }
            );
            assert_eq!(
                text.contains("#define TI_ROULETTE 1"),
                f.roulette && pass != Pass::FrameSeed
            );
            assert_eq!(
                text.contains("#define TI_FRAME_SEED 1"),
                pass == Pass::FrameSeed
            );
            assert!(text.contains("#define TI_UNIFORM_POSE_STRIDE 1"));
            assert_eq!(text.contains("#define TI_RIGID_VERTEX 1"), cache.is_none());
            assert!(text.contains("#define TI_BASIC_VERTEX 1"));
            assert!(!text.contains("#define TI_SINGLE_SUN 1"));
            let has = |name| src.interface_bindings.iter().any(|b| b.name == name);
            assert_eq!(has("frame_grid"), cache.is_some());
            for needed in [
                "prior_pose",
                "prior_secondary",
                "optical_guides",
                "rr_hdr",
                "rr_depth",
                "rr_reflection",
                "rr_motion",
                "surface_nr",
                "surface_base",
                "surface_f0",
            ] {
                assert!(has(needed), "missing {needed}");
            }
            for unused in [
                "secondary_out",
                "feedback_out",
                "film_signals",
                "path_state",
                "local_counts",
            ] {
                assert!(!has(unused), "unnecessary {unused}");
            }
            sources.push(std::rc::Rc::clone(src));
        }
        dxc::compile_batch(
            &sources.iter().map(std::rc::Rc::as_ref).collect::<Vec<_>>(),
            if backend == NativeBackend::Dx12 {
                "dxil"
            } else {
                "spirv"
            },
        )
        .unwrap();
    }

    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    #[test]
    fn filtered_path_cache_separates_seed_lookup_and_resume_bindings() {
        check_cache_queue(false);
        check_cache_queue(true);
    }

    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    fn check_cache_queue(roulette: bool) {
        use super::super::{RayFilter, RayModel, radiance::SeedGrid};
        use crate::native::runtime::program_shader::{dxc, pipeline};
        let api = if cfg!(feature = "dx12") {
            NativeBackend::Dx12
        } else {
            NativeBackend::Vulkan
        };
        let size = [1919, 1079];
        let (layout, mut f) = cutout_fixture(api, Signals::SharedDistances, size);
        f.deferred = false;
        f.inline_path = true;
        f.fused_entry = (api == NativeBackend::Vulkan).then_some(PathEntry::default());
        f.filter = Some(RayFilter::RayReconstruction(RayModel::F));
        f.cdf_tree = true;
        f.stratified_sky = true;
        assert!(f.can_split_daylight());
        assert!(
            !Features {
                stratified_sky: false,
                ..f
            }
            .can_split_daylight()
        );
        assert!(
            !Features {
                lights: LightSelection::Tree,
                ..f
            }
            .can_split_daylight()
        );
        assert!(
            !Features {
                diffuse_only_transmission: false,
                ..f
            }
            .can_split_daylight()
        );
        f.daylight = true;
        let grid = SeedGrid {
            extent: [480, 270],
            cell: None,
        };
        f.roulette = roulette;
        assert!(f.single_cutout_path());
        assert!(
            !Features {
                diffuse_only_transmission: false,
                ..f
            }
            .single_cutout_path()
        );
        f.frame_cache = Some(grid);
        assert!(!f.can_pack_tile(api, (1 << 20) + 1));
        assert!(!Features { filter: None, ..f }.can_pack_tile(api, 2));
        assert!(!f.uses_local_queue());
        f.tile_record = f.can_pack_tile(api, 1 << 20);
        assert!(f.uses_local_queue());
        assert_eq!(f.local_stride(layout), 80);
        let mut sources = vec![];
        for pass in [Pass::FrameSeed, Pass::Integrate, Pass::LocalResume] {
            let extent = if pass == Pass::FrameSeed {
                grid.extent
            } else {
                size
            };
            let program = kernel(extent, layout, f, pass).unwrap();
            let mut batch = crate::native::runtime::compute::ComputeBatch::new();
            pipeline::prewarm(&mut batch, &program, false);
            let crate::shared::shader::ShaderKernelCode::Source { native, .. } =
                &program.passes[0].kernel.code
            else {
                unreachable!()
            };
            let src = native.get().unwrap();
            let has = |name| src.interface_bindings.iter().any(|b| b.name == name);
            assert_eq!(has("path_state"), pass != Pass::FrameSeed);
            assert_eq!(has("local_counts"), pass != Pass::FrameSeed);
            assert_eq!(has("frame_grid"), pass != Pass::LocalResume);
            assert_eq!(
                src.text(false).unwrap().contains("#define TI_ROULETTE 1"),
                roulette && pass != Pass::FrameSeed
            );
            assert_eq!(has("prior_pose"), pass != Pass::LocalResume);
            assert!(has("optical_guides") && has("rr_hdr"));
            sources.push(std::rc::Rc::clone(src));
        }
        let target = if api == NativeBackend::Dx12 {
            "dxil"
        } else {
            "spirv"
        };
        dxc::compile_batch(
            &sources.iter().map(std::rc::Rc::as_ref).collect::<Vec<_>>(),
            target,
        )
        .unwrap();
    }

    #[test]
    fn compact_tile_record_preserves_all_object_and_pixel_bits() {
        let size = [1919, 1079];
        let dx = NativeBackend::Dx12;
        let (layout, mut raw) = cutout_fixture(dx, Signals::Color, size);
        assert!(!raw.can_pack_tile(dx, 1));
        raw.raster_ids = true;
        assert_eq!(raw.local_stride(layout), 56);
        assert!(!raw.can_pack_tile(NativeBackend::Vulkan, 1));
        assert!(!raw.can_pack_tile(dx, (1 << 20) + 1));
        raw.tile_record = raw.can_pack_tile(dx, 1 << 20);
        assert_eq!(raw.local_stride(layout), 52);
        let grid = local_grid(size);
        let row_bytes = grid[0] * LOCAL_SIDE.pow(2) * 52;
        assert_eq!(raw.local_band_rows(layout, grid, row_bytes).unwrap(), 1);
        assert!(raw.local_band_rows(layout, grid, row_bytes - 1).is_err());
    }

    #[test]
    fn fused_filter_requires_matching_motion_and_radiance() {
        use super::super::{RayFilter, RayModel};
        let dx = NativeBackend::Dx12;
        let rr = RayFilter::RayReconstruction(RayModel::F);
        for signals in [Signals::Color, Signals::Split, Signals::SharedDistances] {
            let (_, mut f) = cutout_fixture(dx, signals, [1919, 1079]);
            assert!(!f.accepts_filter(rr));
            assert!(!f.accepts_filter(RayFilter::Reblur));
            f.raster_ids = true;
            assert_eq!(f.accepts_filter(rr), signals == Signals::SharedDistances);
            for method in [RayFilter::Reblur, RayFilter::Relax] {
                assert_eq!(f.accepts_filter(method), signals == Signals::Split);
            }
            if signals != Signals::Color {
                assert!(!f.can_pack_tile(dx, 1));
                f.optical = !f.optical;
                assert!(!f.accepts_filter(rr));
                assert!(!f.accepts_filter(RayFilter::Reblur));
            }
        }
    }

    #[test]
    fn local_path_pixel_and_instance_must_fit_the_short_record() {
        let dx = NativeBackend::Dx12;
        let (layout, mut f) = cutout_fixture(dx, Signals::Color, [1919, 1079]);
        f.deferred = false;
        f.inline_path = true;
        f.punctual = false;
        assert!(f.can_pack_tile(dx, 1 << 20));
        assert!(!f.can_pack_tile(dx, (1 << 20) + 1));
        assert!(!f.can_pack_tile(NativeBackend::Vulkan, 1));
        f.tile_record = true;
        assert_eq!(f.local_stride(layout), 52);
        f.inline_path = false;
        assert!(!f.can_pack_tile(dx, 1));
    }

    #[test]
    fn local_path_filter_never_uses_a_raster_source_or_analytic_punctuals() {
        use super::super::{RayFilter, RayModel};
        for (signals, method) in [
            (Signals::Split, RayFilter::Reblur),
            (
                Signals::SharedDistances,
                RayFilter::RayReconstruction(RayModel::F),
            ),
        ] {
            let (_, mut f) = cutout_fixture(NativeBackend::Dx12, signals, [321, 373]);
            f.deferred = false;
            assert!(!f.accepts_filter(method));
            f.inline_path = true;
            assert!(f.accepts_filter(method));
            assert!(!f.can_split_daylight());
            assert!(
                !Features {
                    raster_ids: true,
                    ..f
                }
                .accepts_filter(method)
            );
            assert!(
                !Features {
                    punctual: true,
                    ..f
                }
                .accepts_filter(method)
            );
            assert!(
                !Features {
                    deferred: true,
                    ..f
                }
                .accepts_filter(method)
            );
            f.optical = !f.optical;
            assert!(!f.accepts_filter(method));
        }
    }

    #[test]
    fn single_cutout_path_requires_a_complete_one_sample_output() {
        let size = [1919, 1079];
        for api in [NativeBackend::Vulkan, NativeBackend::Dx12] {
            for signals in [Signals::Color, Signals::Split, Signals::SharedDistances] {
                let (_, f) = cutout_fixture(api, signals, size);
                assert!(f.single_cutout_path());
                assert!(f.uses_local_queue());
                let wrong_motion = Features {
                    optical: !f.optical,
                    ..f
                };
                let multi = Features {
                    local_single: false,
                    film_single: false,
                    ..f
                };
                assert!(!wrong_motion.single_cutout_path());
                assert!(!multi.single_cutout_path());
                assert!(!Features { local_rows: 0, ..f }.single_cutout_path());
            }
        }
        let (_, f) = cutout_fixture(NativeBackend::Dx12, Signals::Split, size);
        for other in [
            Features { film: true, ..f },
            Features {
                terminal_visibility: false,
                ..f
            },
            Features {
                signals: Signals::Coverage,
                ..f
            },
            Features {
                signals: Signals::Distances,
                ..f
            },
            Features {
                roulette: true,
                ..f
            },
            Features { volume: true, ..f },
            Features {
                clustered: true,
                ..f
            },
            Features { compact: true, ..f },
            Features {
                deferred: false,
                ..f
            },
            Features {
                diffuse_only_transmission: false,
                ..f
            },
            Features {
                masks: MaskSampling::General,
                ..f
            },
            Features {
                fixed_level_queue: false,
                ..f
            },
            Features {
                single_sun: false,
                ..f
            },
        ] {
            assert!(!other.single_cutout_path());
        }
    }

    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    #[test]
    fn filtered_path_keeps_fold_direction_at_both_ends_of_a_sliver() -> Result<()> {
        use super::super::super::SamplingDevice;
        use crate::NativeShaderBatch;
        let ctx = context().unwrap();
        let device = SamplingDevice::new(&ctx);
        let size = [1, 1];
        let kernel = resident::build(
            size,
            &[],
            include_str!("../../../../shaders/sampling/scene/ordered_math.hlsli"),
            "",
            r"
            if(any(p>=settings.region.xy))return;
            // Subtracting x from both tips rounds both edges to (-1,-1,0).
            // The short edge retains the orientation, including reversed winding.
            float3 x=float3(settings.region.xx,0), y=float3(1e-8f,0,0), z=y.yxz;
            float3x3 m=float3x3(1,0,0,0,1,0,0,0,1);
            TI_STORE(p,float4(ti_rg_plane(m,x,y,z).z,ti_rg_plane(m,y,z,x).z,
                              ti_rg_plane(m,z,x,y).z,ti_rg_plane(m,x,z,y).z));
        }",
        )?;
        let image = resident::texture(&device, size)?;
        let mut batch = NativeShaderBatch::new(&ctx);
        let params = batch.buffer(bytemuck::bytes_of(&resident::params(size)).to_vec())?;
        let output = batch.overwrite_texture(&image)?;
        batch.record(&kernel, &[params, output])?;
        batch.submit()?.wait()?;
        let [a, b, c, d] = device.read_f32(&image)?[0];
        assert!(a < 0. && b < 0. && c < 0. && d > 0., "{a} {b} {c} {d}");
        Ok(())
    }

    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    #[test]
    fn local_entry_uses_compute_without_testing_ray_pipeline_support() {
        assert_eq!(
            PathEntry::default().resolve(|| panic!("compute should not probe raygen")),
            PathEntry::Compute
        );
        assert_eq!(
            PathEntry::RayGeneration.resolve(|| false),
            PathEntry::Compute
        );
        assert_eq!(
            PathEntry::RayGeneration.resolve(|| true),
            PathEntry::RayGeneration
        );
    }

    #[cfg(feature = "vulkan")]
    #[test]
    fn local_fusion_preserves_each_output_without_a_queue() {
        use crate::native::runtime::program_shader::{KernelExecution, dxc, pipeline};
        let size = [1919, 1079];
        for signals in [Signals::Color, Signals::Split, Signals::SharedDistances] {
            let (layout, mut f) = cutout_fixture(NativeBackend::Vulkan, signals, size);
            let source = |pass, features| {
                let program = kernel(size, layout, features, pass).unwrap();
                let mut batch = crate::native::runtime::compute::ComputeBatch::new();
                pipeline::prewarm(&mut batch, &program, false);
                let crate::shared::shader::ShaderKernelCode::Source { native, .. } =
                    &program.passes[0].kernel.code
                else {
                    unreachable!()
                };
                std::rc::Rc::clone(native.get().unwrap())
            };
            assert_eq!(f.inline_ray_grid(size), Some([1920, 1080]));
            assert_eq!(f.inline_ray_grid([1921, 1081]), Some([1928, 1088]));
            assert_eq!(f.inline_ray_grid([u32::MAX, 1081]), None);
            assert!(f.uses_local_queue());
            let resume = source(Pass::LocalResume, f);
            let producer = source(Pass::Integrate, f);
            assert_eq!(resume.execution, KernelExecution::Compute);
            f.fused_entry = Some(PathEntry::default());
            assert!(!f.uses_local_queue());
            let compute = source(Pass::Integrate, f);
            assert_eq!(compute.execution, KernelExecution::Compute);
            assert!(
                compute
                    .text(false)
                    .unwrap()
                    .contains("#define TI_FUSED_LOCAL 1")
            );
            f.fused_entry = Some(PathEntry::RayGeneration);
            assert!(!f.uses_local_queue());
            assert!(kernel(size, layout, f, Pass::LocalResume).is_err());
            let rays = source(Pass::Integrate, f);
            assert_eq!(rays.execution, KernelExecution::RayGeneration);
            assert_ne!(producer.key, rays.key);
            assert_eq!(producer.workgroup, rays.workgroup);
            let names = |s: &crate::native::runtime::program_shader::NativeSource| {
                s.interface_bindings
                    .iter()
                    .map(|b| (b.name.clone(), b.kind))
                    .collect::<Vec<_>>()
            };
            let mut expected = names(&producer);
            let before = expected.len();
            expected.retain(|(name, _)| !matches!(name.as_str(), "path_state" | "local_counts"));
            assert_eq!(expected.len() + 2, before);
            assert_eq!(names(&rays), expected);
            assert_eq!(names(&compute), expected);
            assert_ne!(compute.key, rays.key);
            let text = rays.text(false).unwrap();
            assert!(text.contains("DispatchRaysIndex().xy"));
            assert!(!text.contains("MaybeReorderThread"));
            // Compile the generated entry and reflect the buffer ABI. No GPU
            // or RT pipeline support is needed to test this contract.
            dxc::compile_batch(&[&compute, &rays], "spirv").unwrap();
        }
    }

    #[test]
    fn local_record_tracks_reconstructible_fields_and_auxiliary_budget() {
        let mut layout = Layout {
            meshes: 4,
            clustered: false,
            grouped: false,
            masks: 0,
            pages: 0,
            opacity: false,
        };
        let mut f = Features {
            guided: false,
            signals: Signals::Color,
            volume: false,
            standard: true,
            area_only: true,
            lights: LightSelection::SkyOnly,
            ..full_features()
        };
        assert_eq!(f.local_stride(layout), 64);
        assert_eq!(f.local_band_rows(layout, [64, 36], u32::MAX).unwrap(), 12);
        let mapped = Layout { pages: 1, ..layout };
        assert_eq!(f.local_stride(mapped), 144);
        f.rough_base = true;
        assert_eq!(f.local_stride(mapped), 80);
        let mut sun = Features {
            lights: LightSelection::Pair,
            area_only: false,
            deferred: true,
            distant: true,
            terminal_visibility: true,
            single_sun: true,
            ..f
        };
        assert_eq!(sun.local_stride(mapped), 64);
        let mut fixed = Features {
            masks: MaskSampling::SingleCutout,
            linear_repeat: true,
            ..sun
        };
        let dx = crate::NativeBackend::Dx12;
        let vk = crate::NativeBackend::Vulkan;
        let grid = local_grid([1920, 1080]);
        fixed.plan_local_queue(dx, mapped, grid, u32::MAX).unwrap();
        assert!(!fixed.fixed_level_queue);
        fixed.plan_local_queue(vk, mapped, grid, u32::MAX).unwrap();
        assert_eq!(fixed.local_stride(mapped), 56);
        let mut one = Features {
            local_single: true,
            roulette: false,
            linear_page: true,
            ..fixed
        };
        let full = grid[0] * grid[1] * LOCAL_SIDE.pow(2) * 56;
        for api in [dx, vk] {
            one.plan_local_queue(api, mapped, grid, full).unwrap();
            assert_eq!((one.local_rows, one.local_stride(mapped)), (27, 56));
            one.plan_local_queue(api, mapped, grid, full - 1).unwrap();
            assert_eq!(one.local_rows, 9);
            assert_eq!(one.fixed_level_queue, api == vk);
            one.plan_local_queue(api, mapped, local_grid([1951, 1081]), u32::MAX)
                .unwrap();
            assert_eq!(one.local_rows, 28);
            one.plan_local_queue(api, mapped, local_grid([2560, 1440]), u32::MAX)
                .unwrap();
            assert_eq!(one.local_rows, 9);
            one.roulette = true;
            one.plan_local_queue(api, mapped, grid, u32::MAX).unwrap();
            assert_eq!(one.local_rows, 9);
            one.roulette = false;
        }
        let mut filtered = Features {
            signals: Signals::Split,
            film_single: true,
            local_single: false,
            roulette: false,
            ..fixed
        };
        for api in [dx, vk] {
            filtered.signals = Signals::Split;
            filtered
                .plan_local_queue(api, mapped, grid, u32::MAX)
                .unwrap();
            assert_eq!(
                (filtered.local_rows, filtered.local_stride(mapped)),
                (9, 96)
            );
            filtered.signals = Signals::Distances;
            let half = grid[0] * grid[1].div_ceil(2) * LOCAL_SIDE.pow(2) * 96;
            filtered.plan_local_queue(api, mapped, grid, half).unwrap();
            assert_eq!(filtered.local_rows, if api == dx { 14 } else { 9 });
            assert_eq!(filtered.local_stride(mapped), 96);
            filtered
                .plan_local_queue(api, mapped, grid, half - 1)
                .unwrap();
            assert_eq!(filtered.local_rows, 9);
            filtered
                .plan_local_queue(api, mapped, local_grid([2560, 1440]), u32::MAX)
                .unwrap();
            assert_eq!(filtered.local_rows, 9);
        }
        let rr = Features {
            optical: true,
            photons: false,
            adaptive: false,
            ..filtered
        };
        for signals in [Signals::Distances, Signals::SharedDistances] {
            let f = Features { signals, ..rr };
            assert!(f.distance_suffix());
            assert_eq!(f.local_stride(mapped), 96);
            // Two arrays at the binding limit, including blue noise. The
            // producer must fit the three additional UAVs. The suffix has
            // neither these UAVs nor the optical history resources.
            for pages in [1, 13] {
                let table = Layout {
                    pages,
                    masks: 1,
                    opacity: true,
                    ..mapped
                };
                for pass in [Pass::Integrate, Pass::LocalResume] {
                    kernel([1920, 1080], table, Features { blue: true, ..f }, pass).unwrap();
                }
            }
            for ineligible in [
                Features {
                    roulette: true,
                    ..f
                },
                Features {
                    fixed_level_queue: false,
                    ..f
                },
                Features {
                    film_single: false,
                    ..f
                },
                Features {
                    optical: false,
                    ..f
                },
                Features { local_rows: 0, ..f },
            ] {
                assert!(!ineligible.distance_suffix());
            }
        }
        for signals in [Signals::Split, Signals::Coverage] {
            assert!(!Features { signals, ..rr }.distance_suffix());
        }
        assert!(
            !Features {
                signals: Signals::Coverage,
                ..filtered
            }
            .local_cone()
        );
        assert!(
            !Features {
                guided: true,
                ..filtered
            }
            .local_cone()
        );
        filtered.linear_repeat = false;
        filtered
            .plan_local_queue(vk, mapped, grid, u32::MAX)
            .unwrap();
        assert_eq!(filtered.local_stride(mapped), 112);
        fixed.linear_repeat = false;
        fixed.plan_local_queue(vk, mapped, grid, u32::MAX).unwrap();
        assert_eq!(fixed.local_stride(mapped), 64);
        sun.film_single = true;
        assert_eq!(sun.local_stride(mapped), 112 + 64);
        sun.film_single = false;
        sun.single_sun = false;
        assert_eq!(sun.local_stride(mapped), 112);
        f.rough_base = false;
        f.volume = true;
        f.single_solid = true;
        assert_eq!(f.local_stride(layout), 80);
        f.single_solid = false;
        assert_eq!(f.local_stride(layout), 96);
        f.guided = true;
        f.vcm = true;
        assert_eq!(f.local_stride(layout), 240);
        assert_eq!(f.local_band_rows(layout, [64, 36], u32::MAX).unwrap(), 9);
        f.guided = false;
        f.vcm = false;
        f.lights = LightSelection::AtMostOne;
        assert_eq!(f.local_stride(layout), 128);
        layout.pages = 1;
        assert_eq!(f.local_stride(layout), 208);
        f.standard = false;
        assert_eq!(f.local_stride(layout), 256);
        // General Local path with finite lights. Removing a closed medium
        // and changing the filter are independent changes to the record.
        f.linear_maps = true;
        assert_eq!(f.local_stride(layout), 176);
        f.open_only = true;
        assert_eq!(f.local_stride(layout), 96);
        f.linear_maps = false;
        assert_eq!(f.local_stride(layout), 176);
    }

    #[test]
    fn local_guides_fit_texture_tables_and_device_buffer_range() {
        // Two distinct arrays, the complete camera history and a photon
        // proposal all remain live while the local queue is in use.
        let size = [3840, 2160];
        let grid = local_grid(size);
        let mut f = full_features();
        for (masks, pages) in [(0, 0), (1, 1), (1, 3), (3, 1)] {
            let layout = Layout {
                meshes: 4,
                clustered: false,
                grouped: false,
                masks,
                pages,
                opacity: masks != 0,
            };
            assert_eq!(f.local_stride(layout), 384);
            let bytes = grid[0] * LOCAL_SIDE.pow(2) * f.local_stride(layout);
            assert!(f.local_band_rows(layout, grid, bytes - 1).is_err());
            f.local_rows = f.local_band_rows(layout, grid, 128 << 20).unwrap();
            assert_eq!(f.local_rows, 2);
            for pass in [
                Pass::Integrate,
                Pass::LocalResume,
                Pass::Emit,
                Pass::Allocate,
            ] {
                kernel(size, layout, f, pass).unwrap();
            }
        }
    }

    #[test]
    fn adaptive_cost_discounts_only_trusted_expensive_paths() {
        let Some(ctx) = context() else { return };
        let d = super::super::super::SamplingDevice::new(&ctx);
        let size = [1, 1];
        let kernel = resident::build(
            size, &[], include_str!("../../../../shaders/sampling/scene/allocation_math.hlsli"), "",
            "if(p.x==0 && p.y==0)TI_STORE(p,float4(ti_priority(2,1,0),ti_priority(2,9,0),ti_priority(2,1,1),ti_priority(2,9,1))); }",
        ).unwrap();
        let image = resident::texture(&d, size).unwrap();
        resident::step(&d, &kernel, &resident::params(size), &[], &image)
            .unwrap()
            .wait()
            .unwrap();
        let rows = d.read_f32(&image).unwrap();
        let [cold, other, cheap, expensive] = rows[0];
        assert_eq!(cold, other);
        assert!(cheap > expensive && expensive > 0.);
        assert!((cheap / expensive - 3.).abs() < 1e-5);
    }

    #[test]
    fn adaptive_stop_preserves_uncertain_or_new_receivers() {
        let Some(ctx) = context() else { return };
        let d = super::super::super::SamplingDevice::new(&ctx);
        let size = [1, 1];
        let kernel = resident::build(
            size,
            &[],
            include_str!("../../../../shaders/sampling/scene/allocation_math.hlsli"),
            "",
            "if(p.x==0 && p.y==0){
            float4 h=float4(0,0,6,16);
            TI_STORE(p,float4(ti_stop(16,h,0,0.01),ti_stop(16,float4(0,0.5,6,16),0,0.01),
                ti_stop(16,float4(0,0,1,16),0,0.01),ti_stop(16,h,float3(1,1,1),0.01)));} }",
        )
        .unwrap();
        let image = resident::texture(&d, size).unwrap();
        resident::step(&d, &kernel, &resident::params(size), &[], &image)
            .unwrap()
            .wait()
            .unwrap();
        let rows = d.read_f32(&image).unwrap();
        assert_eq!(rows[0], [8., 16., 16., 16.]);
    }

    #[test]
    fn adaptive_stop_enforces_the_error_after_removing_samples() {
        let Some(ctx) = context() else { return };
        let d = super::super::super::SamplingDevice::new(&ctx);
        let size = [2, 1];
        let kernel = resident::build(
            size,
            &[],
            include_str!("../../../../shaders/sampling/scene/allocation_math.hlsli"),
            "",
            "if(p.x==0 && p.y==0){
            float4 h=float4(0,0.00004,5,16);
            TI_STORE(p,float4(ti_stop(16,h,0,0.01),ti_stop(16,h,0,0.005),
                ti_stop(16,h,0,0.02),ti_stop(16,h,0,0)));}
            if(p.x==1 && p.y==0){
            float4 h=float4(0.5,0,5,4);
            TI_STORE(p,float4(ti_highlight_floor(4,h,0.1,0),ti_highlight_floor(4,h,0.6,1),
                ti_highlight_floor(4,0,0.6,0),ti_highlight_floor(4,h,0.6,0)));} }",
        )
        .unwrap();
        let image = resident::texture(&d, size).unwrap();
        resident::step(&d, &kernel, &resident::params(size), &[], &image)
            .unwrap()
            .wait()
            .unwrap();
        // 0.00004 * 16 * (5/4) * (6/4) = 0.0012 per path. At 0.01,
        // at least 12 samples are needed even though the cap is 16.
        let rows = d.read_f32(&image).unwrap();
        let [n, strict, loose, off] = rows[0];
        assert!((12.0..=13.0).contains(&n));
        assert_eq!([strict, loose, off], [16., 8., 16.]);
        assert_eq!(rows[1], [4., 4., 4., 3.]);
    }

    #[test]
    fn guide_gate_rejects_cuts_and_unproductive_receivers() {
        let Some(ctx) = context() else { return };
        let d = super::super::super::SamplingDevice::new(&ctx);
        let size = [1, 1];
        let kernel = resident::build(
            size,
            &[],
            include_str!("../../../../shaders/sampling/scene/world_key.hlsli"),
            "",
            "if(all(p==0)){
            TI_STORE(p,float4(ti_wants_guide(false,1,0,0,1),ti_wants_guide(true,0,0,0,1),
                            ti_wants_guide(true,1,1,0,1),ti_wants_guide(true,1,0,0,1)));} }",
        )
        .unwrap();
        let image = resident::texture(&d, size).unwrap();
        resident::step(&d, &kernel, &resident::params(size), &[], &image)
            .unwrap()
            .wait()
            .unwrap();
        let rows = d.read_f32(&image).unwrap();
        assert_eq!(rows[0], [0., 0., 0., 1.]);
    }

    #[test]
    fn world_refinement_responds_to_normals_energy_and_dark_cells() {
        let Some(ctx) = context() else { return };
        let d = super::super::super::SamplingDevice::new(&ctx);
        let size = [1, 1];
        let kernel = resident::build(
            size, &[], include_str!("../../../../shaders/sampling/scene/world_key.hlsli"), "",
            "if(all(p==0)){
            float4 a=ti_world_tag(float3(-0.01,0,0),0,false);
            float4 b=ti_world_tag(float3(-0.01,0,0),0,true);
            TI_STORE(p,float4(ti_refine(1,0,0),ti_refine(0.7,1,1),ti_refine(1,0,5),a.x==-1 && a.w!=b.w));} }",
        ).unwrap();
        let image = resident::texture(&d, size).unwrap();
        resident::step(&d, &kernel, &resident::params(size), &[], &image)
            .unwrap()
            .wait()
            .unwrap();
        let rows = d.read_f32(&image).unwrap();
        assert_eq!(rows[0], [0., 1., 1., 1.]);
    }

    #[test]
    fn adaptive_pairs_do_not_alias_across_odd_rows() {
        let Some(ctx) = context() else { return };
        let d = super::super::super::SamplingDevice::new(&ctx);
        let size = [1, 1];
        let kernel = resident::build(
            size, &[], include_str!("../../../../shaders/sampling/scene/allocation_math.hlsli"), "",
            "if(all(p==0))TI_STORE(p,float4(ti_tail_slot(uint2(1,1),5),ti_tail_slot(uint2(2,1),5),ti_tail_slot(uint2(3,1),5),ti_tail_slot(uint2(0,2),5))); }",
        ).unwrap();
        let image = resident::texture(&d, size).unwrap();
        resident::step(&d, &kernel, &resident::params(size), &[], &image)
            .unwrap()
            .wait()
            .unwrap();
        let rows = d.read_f32(&image).unwrap();
        assert_eq!(rows[0], [2., 3., 3., 4.]);
    }

    #[test]
    fn complementary_levels_are_stable_across_split_branches() {
        let Some(ctx) = context() else { return };
        let d = super::super::super::SamplingDevice::new(&ctx);
        let size = [17, 1];
        let kernel = resident::build(
            size,
            &[],
            include_str!("../../../../shaders/sampling/scene/world_key.hlsli"),
            "",
            "if(all(p<settings.region.xy)){
            bool a=ti_fine_probe(0,p,1);
            TI_STORE(p,float4(a!=ti_fine_probe(1,p,1),a==ti_fine_probe(1u<<30,p,1),
                ti_world_base(float4(-1,0,0,1),1),ti_world_base(float4(0,1,0,-2),3)));} }",
        )
        .unwrap();
        let image = resident::texture(&d, size).unwrap();
        resident::step(&d, &kernel, &resident::params(size), &[], &image)
            .unwrap()
            .wait()
            .unwrap();
        let rows = d.read_f32(&image).unwrap();
        assert!(rows.iter().all(|p| *p == [1., 1., 0., 0.]));
    }

    #[test]
    fn incident_reflection_stays_inside_a_touching_shell() {
        let Some(ctx) = context() else { return };
        let d = super::super::super::SamplingDevice::new(&ctx);
        let size = [2, 1];
        // The reflector lies 3/8 ULP above a translated vertex. The
        // enclosing plane is 1/4 ULP above it. Rounding the reflector
        // first loses that displacement and then the 3/8 ULP retreat.
        let shader = resident::build(
            size,
            &[],
            concat!(
                "#define TI_PREFIX 3\n// TI_SCENE_FUNCTIONS\n",
                include_str!("../../../../shaders/sampling/scene/media.hlsli")
            ),
            "",
            "if(any(p>=settings.region.xy))return;
             float scale=p.x==0u?1.0f:-4.0f;
             float step=scale*1.1920928955078125e-7f;
             float3 a=float3(scale,0,0),e=float3(1.5f*step,1,0),f=float3(0,0,1);
             float3 origin=ti_incident_origin(a,e,f,0.25f.xx,float3(0.375f*step,0,0));
             TI_STORE(p,float4(origin,0));
             }",
        )
        .unwrap();
        let image = resident::texture(&d, size).unwrap();
        let mut batch = crate::NativeShaderBatch::new(&d.context);
        let data = batch
            .buffer(bytemuck::bytes_of(&resident::params(size)).to_vec())
            .unwrap();
        let output = batch.overwrite_texture(&image).unwrap();
        batch.record(&shader, &[data, output]).unwrap();
        batch.submit().unwrap().wait().unwrap();
        for (origin, scale) in d.read_f32(&image).unwrap().iter().zip([1.0, -4.0]) {
            assert_eq!(origin[0], scale * (1. + f32::EPSILON));
            assert_eq!(&origin[1..3], &[0.25, 0.25]);
        }
    }

    #[test]
    fn sky_search_intervals_cover_exact_cdf_boundaries() {
        let Some(ctx) = context() else { return };
        let d = super::super::super::SamplingDevice::new(&ctx);
        // Include black rows, a sharp isolated peak, a flat tail and the
        // power-of-two case where the last two buckets share one entry.
        for h in [7, 8] {
            let w = 257;
            let mut rgb = vec![[0.; 3]; w * h];
            rgb[w..w + 128].fill([1.; 3]);
            rgb[3 * w + 195] = [4096.; 3];
            let env =
                super::super::GpuEnvironment::from_latlong(&d, [w as u32, h as u32], &rgb).unwrap();
            let data = d.read_f32(env.distribution(false).unwrap()).unwrap();
            let [_, _, rows, cols] = env.extent.map(|v| v as usize);
            assert_eq!(cols, 128);
            let stride = w + 1 + cols / 4;
            let check = |cdf: &[f32], bins: usize, bucket: usize, packed: f32| {
                let lo = packed.to_bits() as usize & 16383;
                let hi = (packed.to_bits() as usize >> 14) & 16383;
                assert!(lo <= hi && hi < cdf.len());
                // An upper_bound search must also skip repeated CDF entries.
                for e in [bucket, bucket + 1] {
                    let target = e as f32 / bins as f32 * cdf[cdf.len() - 1];
                    let exact = cdf.partition_point(|&v| v <= target).min(cdf.len() - 1);
                    assert!(
                        (lo..=hi).contains(&exact),
                        "{bucket}: {exact} outside {lo}..={hi}"
                    );
                }
            };
            let marginal: Vec<_> = data.chunks_exact(stride).map(|r| r[w][2]).collect();
            for b in 0..rows {
                check(&marginal, rows, b, data[b.min(h - 2) * stride + w][3]);
            }
            for row in data.chunks_exact(stride) {
                let cdf: Vec<_> = row[..w].iter().map(|v| v[3]).collect();
                for b in 0..cols {
                    check(&cdf, cols, b, row[w + 1 + b / 4][b % 4]);
                }
            }
            assert_eq!(data[h * stride - 1 - cols / 4][3], 4096.);
        }
    }

    #[test]
    fn concentrated_sky_preserves_flux_and_samples_the_peak_more_often() {
        let Some(ctx) = context() else { return };
        let d = super::super::super::SamplingDevice::new(&ctx);
        for exposure in [1.0, 128.0] {
            let mut rgb = [[exposure; 3]; 256];
            rgb[0] = [256. * exposure; 3];
            let env = super::super::GpuEnvironment::from_latlong(&d, [256, 1], &rgb).unwrap();
            let table = d.read_f32(env.distribution(false).unwrap()).unwrap();
            assert_eq!(&table[0][..3], &rgb[0]);
            assert_eq!(&table[1][..3], &rgb[1]);
            let [total, _, marginal, peak] = table[256];
            let share = table[0][3] / total;
            let expected = 0.75 * 256. / 511. + 0.25 * 65536. / (65536. + 255.);
            assert!((share - expected).abs() < 1e-5, "peak probability {share}");
            assert!((marginal * peak / (2. * 511. * exposure) - 1.).abs() < 1e-5);
        }
    }

    #[test]
    fn sky_projection_preserves_isotropy_rotation_and_exposure() {
        use std::f32::consts::PI;
        let Some(ctx) = context() else { return };
        let d = super::super::super::SamplingDevice::new(&ctx);
        let projection = |sky: &super::super::GpuEnvironment| {
            glam::Vec4::from_array(sky.sky_projection().map(f32::from_bits))
        };
        for exposure in [0., 1., 128.] {
            let sky = super::super::GpuEnvironment::from_latlong(&d, [4, 2], &[[exposure; 3]; 8])
                .unwrap();
            assert!(projection(&sky).abs_diff_eq(glam::Vec4::W * PI, 1e-5));
        }
        for exposure in [0.125, 128.] {
            // Uniform over the northern hemisphere gives E[direction] = Y/2.
            let sky =
                super::super::GpuEnvironment::from_latlong(&d, [1, 2], &[[exposure; 3], [0.; 3]])
                    .unwrap();
            let north = glam::Vec4::new(0., 2. * PI, 0., 0.5 * PI);
            assert!(projection(&sky).abs_diff_eq(north, 1e-5));
            let rotated = sky.rotated([1., 0., 0., 0.]).unwrap();
            assert!(projection(&rotated).abs_diff_eq(north.with_y(-2. * PI), 1e-5));
            assert!(projection(&sky).abs_diff_eq(north, 1e-5));
        }
    }

    #[test]
    fn mis_sky_reweights_in_place_and_restores_standalone_draws() {
        let Some(ctx) = context() else { return };
        let d = super::super::super::SamplingDevice::new(&ctx);
        for exposure in [0.125, 128.] {
            // Integrate a bright polar cap and a smaller equatorial peak.
            let mut rgb = [[exposure; 3]; 128 * 4];
            rgb[7] = [1024. * exposure; 3];
            rgb[129] = [64. * exposure; 3];
            let sky = super::super::GpuEnvironment::from_latlong(&d, [128, 4], &rgb).unwrap();
            let rotated = sky.rotated([0., 1., 0., 0.]).unwrap();
            let original = sky.distribution(false).unwrap();
            let before = d.read_f32(original).unwrap();
            let active = rotated.distribution(true).unwrap();
            assert!(std::ptr::eq(active, rotated.distribution(true).unwrap()));
            assert!(std::rc::Rc::ptr_eq(&original.state, &active.state));
            let table = d.read_f32(active).unwrap();
            let c = std::f32::consts::FRAC_1_SQRT_2;
            let mean = 1. + ((1. - c) * 1023. + c * 63.) / 256.;
            assert!((sky.mean / exposure - mean).abs() < 1e-5);
            let cap = (1. - c) * (1024. - 2. * mean);
            let expected = cap / (cap + c * (64. - 2. * mean));
            let mass = table[128][2] / table[4 * 129 - 1][2];
            assert!((mass - expected).abs() < 1e-5, "polar probability {mass}");
            assert!(mass > before[128][2] / before[4 * 129 - 1][2]);
            for (i, row) in table.chunks_exact(129).enumerate() {
                for (x, pixel) in row[..128].iter().enumerate() {
                    assert_eq!(pixel[..3], rgb[i * 128 + x]);
                }
            }
            // Black CDF rows still have full radiance for uniform and BSDF draws.
            assert_eq!(table[3 * 129 - 1][0], 0.);
            assert_eq!(
                d.read_f32(sky.distribution(false).unwrap()).unwrap(),
                before
            );
            assert_eq!(
                d.read_f32(rotated.distribution(true).unwrap()).unwrap(),
                table
            );
        }
    }

    #[test]
    fn stratified_sky_covers_spatial_and_temporal_quadrants() {
        use super::super::super::{Domain, SamplingDevice, program};
        let Some(ctx) = context() else { return };
        let d = SamplingDevice::new(&ctx);
        let extent = [16, 16];
        let header = resident::routed_prelude(
            ROUTES,
            concat!(
                "\n#define TI_INTEGRATE 1\n#define TI_STRATIFIED_SKY 1\n#define TI_PROGRESSIVE 1\n#define TI_FILM_SINGLE 1\n",
                "// TI_SCENE_FUNCTIONS\n",
                include_str!("../../../../shaders/sampling/scene/path_sample.hlsli")
            ),
        );
        let kernel = program::kernel(
            extent,
            &[],
            &header,
            "",
            "if(all(p<settings.region.xy)){
               uint2 pixel=p;
               float2 light=ti_path_sample(pixel,settings.layout_info.y,0u,0u);
               float2 bsdf=ti_path_sample(pixel,TI_BITCAST(settings.gates.y),0u,0u);
               TI_STORE(p,float4(light,bsdf));
            } }",
        )
        .unwrap();
        let image = resident::texture(&d, extent).unwrap();
        let mut cfg = resident::params(extent);
        cfg[1] = [42, 0, ROUTES.packed(), 0];
        cfg[3][1] = Domain::ScatterDirection as u32;
        cfg[4][1] = Domain::LightSurface as u32;
        cfg[5] = [0, 6, 1, 1];
        let frames: Vec<_> = (0..4)
            .map(|frame| {
                cfg[0][3] = frame;
                resident::step(&d, &kernel, &cfg, &[], &image)
                    .unwrap()
                    .wait()
                    .unwrap();
                d.read_f32(&image).unwrap()
            })
            .collect();
        for y in (0..16).step_by(2) {
            for x in (0..16).step_by(2) {
                // A 2D net alone can still stack the brightest half of
                // the environment vertically and bend a reconstructed edge.
                for frame in &frames {
                    let lower = |x: usize, y: usize| frame[16 * y + x][1] < 0.5;
                    assert_ne!(lower(x, y), lower(x + 1, y));
                    assert_ne!(lower(x, y), lower(x, y + 1));
                    assert_eq!(lower(x, y), lower(x + 1, y + 1));
                }
                for domain in [0, 2] {
                    let mut cells = 0u32;
                    let mut temporal = [0u32; 4];
                    for frame in &frames {
                        let mut spatial = 0u32;
                        for (rank, mask) in temporal.iter_mut().enumerate() {
                            let point = frame[16 * (y + rank / 2) + x + rank % 2];
                            let a = (4. * point[domain]) as u32;
                            let b = (4. * point[domain + 1]) as u32;
                            let quadrant = 1 << ((a >> 1) + 2 * (b >> 1));
                            *mask |= quadrant;
                            spatial |= quadrant;
                            cells |= 1 << (a + 4 * b);
                        }
                        assert_eq!(spatial, 0xf);
                    }
                    assert_eq!(temporal, [0xf; 4]);
                    assert_eq!(cells, 0xffff);
                }
            }
        }
    }

    #[test]
    fn guided_coat_keeps_directions_below_the_base_normal() {
        let Some(ctx) = context() else { return };
        let d = super::super::super::SamplingDevice::new(&ctx);
        let size = [3, 1];
        let source = concat!(
            "#define TI_PREFIX 3\n#define TI_PHOTONS 1\n// TI_SCENE_FUNCTIONS\n",
            include_str!("../../../../shaders/sampling/scene/media.hlsli"),
            include_str!("../../../../shaders/sampling/scene/bsdf.hlsli"),
            include_str!("../../../../shaders/sampling/scene/light_scatter.hlsli"),
            include_str!("../../../../shaders/sampling/scene/guiding.hlsli")
        );
        let shader = resident::build(
            size,
            &["raw_data"],
            source,
            "",
            "if(any(p>=settings.region.xy))return;
            float3 g=float3(0,0,1);
            TiLobes l=ti_uniform_lobes(g);
            l.n=normalize(float3(-2,0,1));
            l.t=ti_axis(l.n);
            l.b=cross(l.n,l.t);
            float4 guide=float4(normalize(float3(2,0,p.x==0?1:-1)),0.1f);
            float4 second=float4(normalize(float3(1,0,1)),0.2f);
            TiScatter x=ti_guided_sample(guide,second,l,g,g,float2(1,0),float2(0,0));
            if(p.x==2){
                x=ti_guided_sample(guide,second,l,g,g,float2(1,0),float2(0.15f,0));
                TI_STORE(p,float4(dot(second.xyz,x.dir),x.pdf,ti_guided_pdf(guide,second,x.dir,ti_bsdf_pdf(l,g,x.dir,g)),0));
                return;
            }
            float pdf=ti_bsdf_pdf(l,g,guide.xyz,g);
            TI_STORE(p,float4(x.pdf,pdf,dot(l.n,guide.xyz),0.7f*pdf+1.432394488f*(0.1f+0.2f*pow(saturate(dot(guide.xyz,second.xyz)),8.0f))));
            }",
        )
        .unwrap();
        let image = resident::texture(&d, size).unwrap();
        let mut batch = crate::NativeShaderBatch::new(&d.context);
        let mut raw = resident::params(size);
        raw[4] = [0, 0, 1f32.to_bits(), 0.5f32.to_bits()];
        raw[5] = [4, 0, (1f32 / 1.5).to_bits(), 0];
        let data = batch.buffer(bytemuck::bytes_of(&raw).to_vec()).unwrap();
        let output = batch.overwrite_texture(&image).unwrap();
        batch.record(&shader, &[data, data, output]).unwrap();
        batch.submit().unwrap().wait().unwrap();
        let rows = d.read_f32(&image).unwrap();
        let [sampled, coat, base_cos, expected] = rows[0];
        assert!(coat > 0. && base_cos < 0.);
        assert!((sampled - expected).abs() < 1e-5);
        assert_eq!(rows[1][0], 0., "geometric backface");
        assert!(rows[2][0] > 0.999 && rows[2][1] > 0.);
        assert!((rows[2][1] - rows[2][2]).abs() < 1e-5);
    }

    // Use the actual integration sampler. Each row is one pixel and each
    // column is one path. Uniform 1D histograms alone missed the coupling.
    #[test]
    fn stratified_domains_are_progressive_and_do_not_lock_hemispheres() {
        use super::super::super::{Domain, SamplingDevice, program};
        let Some(ctx) = context() else { return };
        let d = SamplingDevice::new(&ctx);
        let extent = [256, 512];
        let header = resident::routed_prelude(
            ROUTES,
            concat!(
                "\n#define TI_INTEGRATE 1\n#define TI_PROGRESSIVE 1\n",
                "// TI_SCENE_FUNCTIONS\n",
                include_str!("../../../../shaders/sampling/scene/path_sample.hlsli")
            ),
        );
        let kernel = program::kernel(
            extent,
            &[],
            &header,
            "",
            "if(all(p<settings.region.xy)){
                uint2 pixel=uint2(p.y,0);
                float2 choice=ti_path_sample(pixel,settings.layout_info.x,0u,p.x);
                float2 direction=ti_path_sample(pixel,settings.layout_info.y,0u,p.x);
                TI_STORE(p,float4(choice,direction));
            } }",
        )
        .unwrap();
        let image = resident::texture(&d, extent).unwrap();
        let draw = |count: u32, frame: u32| {
            let mut cfg = resident::params(extent);
            cfg[0][3] = frame;
            cfg[1] = [42, count.next_power_of_two().ilog2(), ROUTES.packed(), 0];
            cfg[4] = [
                Domain::ScatterChoice as u32,
                Domain::ScatterDirection as u32,
                0,
                0,
            ];
            cfg[5] = [0, 6, count, 1];
            resident::step(&d, &kernel, &cfg, &[], &image)
                .unwrap()
                .wait()
                .unwrap();
            d.read_f32(&image).unwrap()
        };
        let full = draw(256, 1);
        for n in [16, 64, 128, 256] {
            let mut variance = 0.;
            for row in full.as_chunks::<256>().0 {
                let mut cells = [[false; 256]; 2];
                let mut same = 0;
                for p in &row[..n] {
                    assert!(p.iter().all(|&x| (0.0..1.0).contains(&x)));
                    same += usize::from((p[0] < 0.5) == (p[2] < 0.5));
                    for (seen, pair) in cells.iter_mut().zip(p.chunks_exact(2)) {
                        let cols = 1 << (n.ilog2() / 2);
                        let rows = n / cols;
                        let cell = (pair[0] * cols as f32) as usize
                            + cols * (pair[1] * rows as f32) as usize;
                        assert!(!seen[cell], "duplicate dyadic cell at {n} SPP");
                        seen[cell] = true;
                    }
                }
                variance += (same as f64 / n as f64 - 0.5).powi(2);
            }
            // Allow twice the variance of independently permuted pairs.
            let scaled = variance * n as f64 / f64::from(extent[1]);
            assert!(
                scaled < 1.,
                "joint half-plane variance at {n} SPP: {scaled}"
            );
        }
        for n in [16, 64, 128, 144] {
            let shorter = draw(n, 1);
            for (a, b) in shorter
                .as_chunks::<256>()
                .0
                .iter()
                .zip(full.as_chunks::<256>().0)
            {
                assert!(
                    a[..n as usize] == b[..n as usize],
                    "changed prefix at {n} SPP"
                );
            }
        }
        let next = draw(256, 2);
        assert_ne!(next[0], full[0]);
        assert_ne!(next[1], full[1]);
        // Crossing a frame epoch for the largest budget must not disturb
        // the common prefix or make every frame visit the same point set.
        let high = draw(65536, 65537);
        let short = draw(128, 65537);
        assert!(high[..128] == short[..128]);
        assert!(!next[..256].contains(&full[0]));
    }
    #[test]
    fn independent_domain_permutations_cover_joint_quadrants() {
        let Some(ctx) = context() else { return };
        let d = super::super::super::SamplingDevice::new(&ctx);
        let extent = [256, 4];
        let kernel = resident::build(
            extent,
            &[],
            include_str!("../../../../shaders/sampling/scene/domain_index.hlsli"),
            "",
            "if(all(p<settings.region.xy)){
                uint x=ti_domain_index(p.x,ti_pcg(2*p.y+1),8);
                uint y=ti_domain_index(p.x,ti_pcg(2*p.y+2),8);
                TI_STORE(p,float4(x,y,0,0));
            } }",
        )
        .unwrap();
        let image = resident::texture(&d, extent).unwrap();
        resident::step(&d, &kernel, &resident::params(extent), &[], &image)
            .unwrap()
            .wait()
            .unwrap();
        for row in d.read_f32(&image).unwrap().as_chunks::<256>().0 {
            let mut quadrants = [0; 4];
            let mut seen = [[false; 256]; 2];
            for p in row {
                for i in 0..2 {
                    let k = p[i] as usize;
                    assert!(!seen[i][k]);
                    seen[i][k] = true;
                }
                quadrants[(p[0] as usize & 1) * 2 + (p[1] as usize & 1)] += 1;
            }
            assert!(quadrants.iter().all(|&n| n > 24), "{quadrants:?}");
        }
    }
}
