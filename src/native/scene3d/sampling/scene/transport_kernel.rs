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
}
// Environment and a single finite emitter have equal selection mass,
// but different sampling code. Include that distinction in the kernel key.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum LightSelection {
    NeeAt,
    AtMostOne,
    SkyOnly,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum MaskSampling {
    General,
    PointCutouts,
    IndexedPointCutouts,
    StreamingPointCutouts,
    BlockCutouts,
    IndexedCutouts,
    Repeat,
    CornerRepeat,
    PackedCorners,
    SingleCutout,
}
impl MaskSampling {
    pub(super) fn for_scene(scene: &super::QueryView, local: bool, linear_repeat: bool) -> Self {
        if local && scene.stream_slots != 0 && scene.opacity.point_cutouts() {
            // The immutable chart table is optional and can change on each
            // membership edit. Select it from the scene header at dispatch.
            Self::StreamingPointCutouts
        } else if local && scene.opacity.has_uv_table() && scene.opacity.point_cutouts() {
            Self::IndexedPointCutouts
        } else if local && scene.opacity.has_uv_table() {
            Self::IndexedCutouts
        } else if local && scene.opacity.block_cutouts {
            Self::BlockCutouts
        } else if local && scene.opacity.point_cutouts() {
            Self::PointCutouts
        } else if scene.extended || !scene.opacity.repeat_bilinear() {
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
// Distinguish the guide owner and a fixed second stratum from the
// variable-index suffix of a larger film. Standard keeps the existing
// single-draw and general (e.g. adaptive or split) paths unchanged.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum GuideDraw {
    Standard,
    First,
    Second,
    Remaining,
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "Independent HLSL compilation switches."
)]
pub(super) struct Features {
    pub tuning: super::tuning::Variant,
    pub point_program: Option<crate::scene3d::pbr::PointPathShader>,
    pub reference_window: bool,
    pub reference_probe: bool,
    pub surface_hits: bool,
    pub inline_path: bool,
    pub frame_cache: Option<super::radiance::SeedGrid>,
    pub nrc: bool,
    pub layers: bool,
    pub nee_feedback: bool,
    pub sky_patches: bool,
    pub flat_sky: bool,
    pub nee_segment_footprint: bool,
    pub tile_record: bool,
    pub film_single: bool,
    pub filtered_path: bool,
    pub standalone: bool,
    // Launching the two queued lighting passes as rays keeps their queue.
    pub fused: bool,
    pub entry: PathEntry,
    pub reorder_resume: bool,
    pub hit_resume: bool,
    pub fixed_level_queue: bool,
    pub vertex_fetch: VertexFetch,
    pub progressive: bool,
    pub opaque: bool,
    pub thin_direct: bool,
    pub diffuse_only_transmission: bool,
    pub adaptive: bool,
    pub compact: bool,
    pub blue: bool,
    pub rtxpt: bool,
    pub sparse_lighting: bool,
    pub prepare_guides: bool,
    pub stratify_glass: bool,
    pub guided: bool,
    pub signals: Signals,
    pub volume: bool,
    pub open_only: bool,
    pub single_solid: bool,
    pub glass_profile: bool,
    pub albedo_profile: bool,
    pub compact_path_materials: bool,
    pub translation_only_geometry: bool,
    pub raw_vertex_keys: bool,
    pub sealed_receiver_faces: u8,
    pub standard: bool,
    pub base_map_only: bool,
    pub linear_maps: bool,
    pub point_maps: bool,
    pub point_color: bool,
    pub point_dielectric: bool,
    pub directional_analytics: bool,
    pub core_maps: bool,
    pub core_repeat: bool,
    pub simple_lobes: bool,
    pub no_scattering: bool,
    pub scattering_guides: bool,
    pub punctual_volume_spots: bool,
    pub linear_repeat: bool,
    pub linear_page: bool,
    pub rough_base: bool,
    pub white_specular: bool,
    pub terminal_visibility: bool,
    pub masks: MaskSampling,
    pub area_only: bool,
    pub mesh_lights_only: bool,
    pub ies_profiles: bool,
    pub cdf_tree: bool,
    pub lights: LightSelection,
    pub roulette: bool,
    pub distant: bool,
    pub single_sun: bool,
    pub local_rows: u32,
    pub local_single: bool,
    pub guide_draw: GuideDraw,
    pub photons: bool,
    pub vcm: bool,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Pass {
    Integrate,
    FrameSeed,
    CameraGuides,
    LocalResume,
    Allocate,
    Emit,
}
// One region spans five 8x8 groups on each axis. The resume dispatch
// includes padding so that even a partial right/bottom region has all ranks.
pub(super) const LOCAL_SIDE: u32 = 40;
pub(super) fn local_grid(size: [u32; 2]) -> [u32; 2] {
    size.map(|n| n.div_ceil(LOCAL_SIDE))
}
impl Features {
    // This queue carries an outgoing ray, not an accepted vertex. Its
    // record has space for eight nested instance IDs and full derivatives.
    // All rays in this launch share the sample index. Analytic panels
    // and participating media still need the inline segment data.
    pub(super) fn can_queue_rays(self, layout: Layout) -> bool {
        self.prepare_guides
            && self.can_prepare_guides(0)
            && self.entry == PathEntry::RayGeneration
            && self.area_only
            && !self.sparse_lighting
            && !self.nee_segment_footprint
            && !self.linear_maps
            && !self.rough_base
            && !self.linear_repeat
            && !self.terminal_visibility
            && if self.open_only {
                self.point_maps
                    && self.local_single
                    && self.frame_cache.is_none()
                    && !self.nrc
                    && !self.layers
            } else {
                self.sky_patches && self.inline_stride(layout) >= 224
            }
    }
    fn local_receiver(self) -> bool {
        self.lights != LightSelection::SkyOnly || !self.area_only
    }

    // Only hits enter the queue. With just the sun and sky there is no
    // emissive surface or panel to reweight against the previous sample.
    // A single filtered sample needs only the unfinished radiance split.
    pub(super) const fn local_cone(self) -> bool {
        self.single_sun
            && self.point_program.is_none()
            && match self.signals {
                Signals::Color => !self.film_single || self.rtxpt,
                Signals::Split => self.film_single,
            }
            && !self.guided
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

    pub(super) fn local_size(self, size: [u32; 2]) -> [u32; 2] {
        [
            local_grid(size)[0] * LOCAL_SIDE,
            self.local_rows * LOCAL_SIDE,
        ]
    }

    // Either guide consumer can publish its first-hit data in one draw.
    // The first indirect receiver must use the same roulette rule for
    // split lighting plugins and for the built-in reconstruction pass.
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
            && (self.rtxpt || self.signals == Signals::Split)
            && !self.inline_path
            && !self.guided
            && !self.photons
            && self.standard
            // Cached paths only fuse for the fixed-map RR surface producer.
            // ORCA can own selected output pixels. SHaRC only writes cache data.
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

    pub(super) const fn uses_local_queue(self) -> bool {
        self.local_rows != 0
            && !self.fused
            && !self.fused_surface_path()
            && (self.frame_cache.is_none()
                || (self.nee_feedback && self.volume && self.rtxpt && self.local_single))
    }

    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub(super) fn can_keep_raw_paths(
        self,
        backend: crate::NativeBackend,
        layout: Layout,
        no_scattering: bool,
    ) -> bool {
        // The measured workloads differ by backend. Vulkan retains its
        // textured NEE-AT path and evaluates alpha in the inline queries.
        let compatible = match backend {
            crate::NativeBackend::Dx12 => {
                self.area_only
                    && self.volume
                    && self.point_program.is_none()
                    && !layout.opacity
                    && layout.pages == 0
            }
            crate::NativeBackend::Vulkan => self.nee_feedback && layout.pages == 1,
            crate::NativeBackend::Metal => false,
        };
        self.uses_local_queue()
            && self.local_single
            && self.signals == Signals::Color
            && self.standard
            && compatible
            && no_scattering
            && self.frame_cache.is_none()
            && !layout.software
            && !self.rtxpt
            && !self.nrc
            && !self.layers
            && !self.guided
            && !self.prepare_guides
            && !self.film_single
            && !self.thin_direct
            && !self.adaptive
            && !self.compact
            && !self.photons
    }

    // The guide pass owns one NEE scratch record per pixel. Only the
    // single-sample Local path has the required producer and lifetime.
    pub(super) fn orca_reconstruction(self) -> bool {
        self.prepare_guides
            && self.can_prepare_guides(0)
            && !self.sparse_lighting
            && self.simple_lobes
            && self
                .frame_cache
                .is_some_and(|grid| grid.kind == super::radiance::CacheKind::Orca)
    }

    pub(super) fn plan_camera_guides(
        &mut self,
        instances: usize,
        samples: u32,
        sampling: super::PathSampling,
        branches: u32,
    ) {
        // The queue already serializes dense strata. A variable budget,
        // caustic split or cache writer does not have this ownership rule.
        self.guide_draw = if samples > 1
            && sampling == super::PathSampling::Stratified
            && branches == 1
            && self.progressive
            && !self.sparse_lighting
            && self.frame_cache.is_none()
            && !self.nrc
        {
            if samples == 2 {
                GuideDraw::Second
            } else {
                GuideDraw::Remaining
            }
        } else {
            GuideDraw::Standard
        };
        self.prepare_guides = self.can_prepare_guides(instances);
        if !self.prepare_guides {
            self.guide_draw = GuideDraw::Standard;
        }
    }

    // The independent camera pass reuses the lighting target for eight
    // losslessly encoded object indices until the integrator consumes it.
    // Each sample gets its own visibility record. Only the first owns RR.
    pub(super) fn can_prepare_guides(self, instances: usize) -> bool {
        self.uses_local_queue()
            && (self.local_single || self.guide_draw != GuideDraw::Standard)
            && self.rtxpt
            && self.signals == Signals::Color
            && self.nee_feedback
            && self.volume
            && (!self.open_only || self.point_maps)
            && !self.single_solid
            && self.no_scattering
            && self.core_maps
            && !self.inline_path
            && !self.compact
            && !self.adaptive
            && !self.guided
            && !self.photons
            && !self.vcm
            && instances <= 0x7fff
    }

    // Inline visibility belongs to the private single-color producer.
    // Split plugins consume the separate primary pass, even at 1 SPP.
    fn single_cutout_path(self) -> bool {
        self.signals == Signals::Color
            && self.local_single
            && !self.rtxpt
            && self.terminal_visibility
            && self.inline_path
            && self.fixed_local()
            && !self.compact
            && !self.volume
            && self.rough_base
            && self.base_map_only
            && self.diffuse_only_transmission
            && self.masks == MaskSampling::SingleCutout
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
            return false;
        }
        backend == crate::NativeBackend::Dx12
            && self.inline_path
            && self.uses_local_queue()
            && self.signals == Signals::Color
    }

    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub(super) fn fused_grid(
        self,
        backend: crate::NativeBackend,
        size: [u32; 2],
    ) -> Option<[u32; 2]> {
        match backend {
            crate::NativeBackend::Vulkan => self.inline_ray_grid(size),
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
        if self.fused_surface_path() {
            self.local_rows = grid[1];
            return Ok(());
        }
        // A single color pass can consume the whole viewport.
        let full = self.local_single && (vulkan || self.linear_page);
        if fixed && !self.roulette && full {
            self.fixed_level_queue = true;
            let [cols, rows] = grid;
            let capacity =
                max_bytes.min(128 << 20) / self.local_stride(layout) / LOCAL_SIDE.pow(2) / cols;
            let band = rows;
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
        if self.hit_resume && self.can_queue_rays(layout) {
            if self.point_maps && self.open_only {
                // Pixel and payload, endpoint contact, cosine sky proposal axis.
                return 4 + 5 * 16 + 20 + 12;
            }
            // One pixel ID and five uint4 planes, then eight instance IDs,
            // four float3 derivatives and the source face + departure.
            return 4 + 5 * 16 + 8 * 4 + 4 * 12 + 20;
        }
        self.inline_stride(layout)
    }

    fn inline_stride(self, layout: Layout) -> u32 {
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
            // Absorption and refraction still need the stack. Only free
            // flight needs the origin of the segment crossing the queue.
            let stack = if self.single_solid {
                16
            } else if self.standard {
                32
            } else {
                64
            };
            stack + 16 * u32::from(!self.standard && !self.no_scattering)
        } else {
            0
        };
        let receiver = if !self.local_receiver() {
            0
        } else if self.nee_feedback && self.area_only {
            16 // Previous BSDF density, padded to the next float4.
        } else {
            32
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
            + receiver
            + if self.film_single {
                64
            } else {
                112 * u32::from(self.signals != Signals::Color || self.guided)
            }
            + 16 * u32::from(self.guided)
            + 16 * u32::from(self.vcm)
    }
}

pub(super) fn kernel(
    size: [u32; 2],
    layout: Layout,
    features: Features,
    pass: Pass,
) -> Result<ShaderPipeline> {
    let integrate = matches!(pass, Pass::Integrate | Pass::FrameSeed | Pass::CameraGuides);
    if pass == Pass::CameraGuides && !features.prepare_guides {
        return Err(super::invalid(
            "camera preparation requires a single guided path",
        ));
    }
    if pass == Pass::FrameSeed && features.frame_cache.is_none() {
        return Err(super::invalid("seed dispatch requires frame cache"));
    }
    let allocate = pass == Pass::Allocate;
    let emit = pass == Pass::Emit;
    let features = if emit || allocate {
        Features {
            standalone: false,
            filtered_path: false,
            fused: false,
            entry: PathEntry::Compute,
            reorder_resume: false,
            hit_resume: false,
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
            guide_draw: GuideDraw::Standard,
            guided: false,
            rtxpt: false,
            ..features
        }
    } else {
        features
    };
    let Features {
        tuning,
        point_program,
        reference_window,
        reference_probe,
        surface_hits,
        inline_path,
        frame_cache,
        nrc,
        layers,
        nee_feedback,
        sky_patches,
        flat_sky,
        nee_segment_footprint,
        tile_record,
        film_single,
        filtered_path,
        standalone,
        fused,
        entry,
        reorder_resume,
        hit_resume,
        fixed_level_queue,
        vertex_fetch,
        progressive,
        opaque,
        thin_direct,
        diffuse_only_transmission,
        adaptive,
        compact,
        blue,
        signals,
        guided,
        rtxpt,
        sparse_lighting,
        prepare_guides,
        stratify_glass,
        volume,
        open_only,
        single_solid,
        glass_profile,
        albedo_profile,
        compact_path_materials,
        translation_only_geometry,
        raw_vertex_keys,
        sealed_receiver_faces,
        standard,
        base_map_only,
        linear_maps,
        point_maps,
        point_color,
        point_dielectric,
        directional_analytics,
        core_maps,
        core_repeat,
        simple_lobes,
        no_scattering,
        scattering_guides,
        punctual_volume_spots,
        linear_repeat,
        linear_page,
        rough_base,
        white_specular,
        terminal_visibility,
        masks,
        area_only,
        mesh_lights_only,
        ies_profiles,
        cdf_tree,
        lights,
        roulette,
        distant,
        single_sun,
        local_rows,
        local_single,
        guide_draw,
        vcm,
        photons,
    } = features;
    // Sparse updates estimate radiance only. Camera reconstruction owns
    // the full-resolution pass and its complete set of guide outputs.
    let sharc_update = pass == Pass::FrameSeed && frame_cache.is_some_and(|g| g.kind.sharc());
    let rtxpt = rtxpt && !sharc_update;
    let local = local_rows != 0;
    // Only the producer tests camera pixel ownership. The continuation
    // sees exactly the paths the producer kept and can query deeper hits.
    let queued =
        features.uses_local_queue() && !matches!(pass, Pass::FrameSeed | Pass::CameraGuides);
    let fused = fused && integrate;
    // A fused view may use RayGen. Its sparse update has no image output
    // to bind to the RayGen launch and must keep the buffer-only dispatch.
    let raw_single_dispatch =
        !queued && !fused && pass == Pass::Integrate && entry == PathEntry::RayGeneration;
    let raygen = !sharc_update
        && (raw_single_dispatch || fused || (queued && prepare_guides))
        && entry == PathEntry::RayGeneration;
    let hit = queued && raygen && hit_resume && features.can_queue_rays(layout);
    let reorder = raygen && pass == Pass::LocalResume && reorder_resume;
    if pass == Pass::LocalResume && !queued {
        return Err(super::invalid("Local resume requires a continuation queue"));
    }
    let split = signals != Signals::Color && !sharc_update;
    let mut inputs = vec![
        "emitters",
        "light_distribution",
        "sky",
        "raw_data",
        "previous",
        "primary_hits",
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
    if film_single && local && split {
        inputs.push("film_signals");
    } else if split {
        inputs.extend(["prior_signals", "feedback_out"]);
    }
    if rtxpt {
        inputs.extend(["prior_pose", "secondary_out"]);
    } else if nee_feedback {
        inputs.push("prior_pose");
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
    if frame_cache.is_some() {
        if !local || compact || guided || photons || !(integrate || queued) {
            return Err(super::invalid("incompatible frame cache consumer"));
        }
        inputs.push(if pass == Pass::FrameSeed {
            "frame_grid"
        } else {
            "cache_read"
        });
    }
    if nee_feedback {
        inputs.extend(["nee_prior", "nee_output"]);
    }
    let layers = layers && pass != Pass::CameraGuides;
    if layers {
        inputs.push("path_layers");
    }
    let nrc = nrc && pass != Pass::CameraGuides;
    if nrc {
        inputs.push("nrc_records");
    }
    if queued {
        inputs.extend(["path_state", "local_counts"]);
    }
    layout.append_inputs(&mut inputs, true);
    let mut specialization = String::new();
    tuning.define(&mut specialization);
    if thin_direct {
        specialization.push_str("#define TI_THIN_DIRECT 1\n");
    }
    if let Some(program) = point_program {
        specialization.push_str(concat!(
            "#define TI_POINT_PROGRAM 1\n#define TI_POINT_PARAM(i) asfloat(TI_RAW(25u+(i)))\n",
            "#define TI_POINT_COUNT (TI_RAW(33u).x)\n",
            "#define TI_POINT_ROW(i) TI_RAW(34u+(i))\n",
            "#define TI_POINT_WORD(i) TI_RAW_WORD(34u,(i))\n",
        ));
        if layout.pages > 1 {
            specialization.push_str("#define TI_POINT_LOOKUP 1\n");
        }
        if program.emission.is_some() {
            specialization.push_str("#define TI_POINT_EMISSION 1\n");
        }
    }
    if reference_probe {
        specialization.push_str("#define TI_PIXEL_PROBE 1\n");
    } else if layers {
        specialization.push_str("#define TI_LAYERS 1\n");
    }
    if nrc {
        specialization.push_str("#define TI_NRC 1\n");
    }
    let reconstruct = features.orca_reconstruction();
    if reconstruct {
        specialization.push_str("#define TI_ORCA_RECONSTRUCT 1\n");
    }
    if hit {
        specialization.push_str("#define TI_HIT_QUEUE 1\n");
        if matches!(pass, Pass::Integrate | Pass::LocalResume) {
            if point_dielectric {
                specialization.push_str("#define TI_ATLAS_DIELECTRIC 1\n");
            }
            if directional_analytics {
                specialization.push_str("#define TI_DIRECTIONAL_ANALYTICS 1\n");
            }
        }
        if point_maps && open_only {
            specialization.push_str("#define TI_OPEN_HIT 1\n");
        }
        use std::fmt::Write as _;
        writeln!(
            specialization,
            "#define TI_HIT_STRIDE {}u",
            features.local_stride(layout)
        )
        .map_err(|_| super::invalid("hit queue stride specialization"))?;
        if pass == Pass::LocalResume {
            specialization.push_str("#define TI_HIT_DRIVEN 1\n");
            if reorder {
                specialization.push_str(
                    "#define TI_INVOKE_REORDER(hit,last) dx::MaybeReorderThread(hit,last,1u)\n",
                );
            }
        }
    }
    if reorder && !hit {
        specialization.push_str(
            "#if TI_DXR_REORDER\n#define TI_REORDER_HIT(last) dx::MaybeReorderThread(uint(last),1u)\n#endif\n",
        );
    }
    specialization.push_str(if rtxpt {
        "#define TI_RTXPT 1\n"
    } else {
        "#define TI_RTXPT 0\n"
    });
    if nee_feedback {
        specialization.push_str("#define TI_NEE_FEEDBACK 1\n");
        if sky_patches {
            specialization.push_str(super::environment::PATCH_DEFINES);
            specialization.push('\n');
        }
        if nee_segment_footprint {
            specialization.push_str("#define TI_NEE_SEGMENT_FOOTPRINT 1\n");
        }
    }
    // Reading a prepared primary does not require the RR output bindings.
    // SHaRC owns a separate update dispatch even on the all-pixel path.
    if prepare_guides && (rtxpt || sharc_update) {
        specialization.push_str(match guide_draw {
            GuideDraw::Standard => "",
            GuideDraw::First => "#define TI_FIRST_STRATUM 1\n",
            GuideDraw::Second => "#define TI_MULTI_GUIDES 1\n#define TI_GUIDE_PAIR 1\n",
            GuideDraw::Remaining => "#define TI_MULTI_GUIDES 1\n",
        });
        if raygen {
            specialization.push_str("#define TI_RAYGEN_QUEUE 1\n");
        }
        specialization.push_str(match pass {
            Pass::CameraGuides => "#define TI_PREPARE_GUIDES 1\n",
            Pass::Integrate | Pass::FrameSeed => "#define TI_REUSE_GUIDES 1\n",
            Pass::LocalResume => "#define TI_REUSE_GUIDES 1\n#define TI_GUIDE_SUFFIX 1\n",
            _ => "",
        });
    }
    if rtxpt && sparse_lighting {
        specialization.push_str("#define TI_SPARSE_LIGHTING 1\n");
    }
    if rtxpt && stratify_glass {
        specialization.push_str("#define TI_STRATIFY_GLASS 1\n");
    }
    if let Some(grid) = frame_cache.filter(|_| pass != Pass::CameraGuides) {
        specialization.push_str("#define TI_FRAME_CACHE 1\n");
        if grid.kind.orca() {
            specialization.push_str("#define TI_ORCA 1\n");
        }
        if grid.kind.sharc() {
            specialization.push_str("#define TI_SHARC 1\n");
        }
        if pass == Pass::FrameSeed {
            specialization.push_str("#define TI_FRAME_SEED 1\n");
        } else {
            specialization.push_str("#define TI_FRAME_SEED 0\n#define frame_grid cache_read\n");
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
        if !features.local_cone()
            || masks != MaskSampling::SingleCutout
            || !linear_repeat
            || !rough_base
            || !diffuse_only_transmission
            || split
            || rtxpt
        {
            return Err(super::invalid("invalid Local camera consumer"));
        }
        specialization.push_str("#define TI_INLINE_PATH 1\n");
    }
    if masks == MaskSampling::StreamingPointCutouts {
        specialization.push_str("#define TI_STREAMED_CHARTS 1\n");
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
    if matches!(
        masks,
        MaskSampling::IndexedCutouts
            | MaskSampling::IndexedPointCutouts
            | MaskSampling::StreamingPointCutouts
    ) {
        specialization.push_str("#define TI_INDEXED_CUTOUTS 1\n");
    }
    if matches!(
        masks,
        MaskSampling::BlockCutouts | MaskSampling::IndexedCutouts
    ) {
        specialization.push_str("#define TI_BLOCK_CUTOUTS 1\n");
    } else if matches!(
        masks,
        MaskSampling::PointCutouts
            | MaskSampling::IndexedPointCutouts
            | MaskSampling::StreamingPointCutouts
    ) {
        specialization.push_str("#define TI_POINT_CUTOUTS 1\n");
    } else if masks != MaskSampling::General {
        specialization.push_str("#define TI_REPEAT_BILINEAR 1\n");
    }
    if standard {
        specialization.push_str("#define TI_STANDARD 1\n");
    }
    if mesh_lights_only {
        specialization.push_str("#define TI_MESH_LIGHTS_ONLY 1\n");
    }
    if open_only {
        specialization.push_str("#define TI_OPEN_ONLY 1\n");
    }
    if simple_lobes {
        specialization.push_str("#define TI_SIMPLE_LOBES 1\n");
    }
    if no_scattering || raw_single_dispatch {
        specialization.push_str("#define TI_NO_SCATTERING 1\n");
    }
    if rtxpt && scattering_guides {
        specialization.push_str("#define TI_SCATTERING_GUIDES 1\n");
    }
    if punctual_volume_spots {
        specialization.push_str("#define TI_PUNCTUAL_VOLUME_SPOTS 1\n");
    }
    if core_repeat {
        specialization.push_str("#define TI_CORE_REPEAT 1\n");
    }
    if core_maps {
        specialization.push_str("#define TI_CORE_MAPS 1\n");
    }
    if point_maps {
        specialization.push_str("#define TI_POINT_MAPS 1\n");
    }
    if flat_sky {
        specialization.push_str("#define TI_FLAT_SKY 1\n");
    }
    if point_color {
        specialization.push_str("#define TI_POINT_COLOR 1\n");
    }
    if linear_maps {
        specialization.push_str("#define TI_LINEAR_MAPS 1\n");
    }
    if standard || base_map_only || linear_maps || core_maps {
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
    if reference_window {
        specialization.push_str("#define TI_REFERENCE_WINDOW 1\n");
    }
    if standalone {
        specialization.push_str("#define TI_STANDALONE 1\n");
    }
    if progressive {
        specialization.push_str("#define TI_PROGRESSIVE 1\n");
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
    if fused {
        specialization.push_str(include_str!(
            "../../../../shaders/sampling/scene/ordered_math.hlsli"
        ));
    }
    // The DXIL split producer publishes primary guides before queueing.
    let dx_cutout = cfg!(feature = "dx12") && queued && features.single_cutout_path();
    let split_primary = dx_cutout && signals == Signals::Split;
    if dx_cutout && signals == Signals::Color {
        specialization.push_str("#define TI_LOCAL_SUN_COLOR 1\n");
    }
    if split_primary {
        specialization.push_str("#define TI_LOCAL_SUN_SPLIT 1\n");
        specialization
            .push_str("#define TI_LOCAL_GUIDES 1\n#define TI_GUIDE_SUFFIX TI_LOCAL_RESUME\n");
    }
    if tile_record && queued {
        specialization.push_str("#define TI_TILE_RECORD 1\n");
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
    if single_sun || vertex_fetch != VertexFetch::General {
        specialization.push_str("#define TI_BASIC_VERTEX 1\n");
    }
    if ies_profiles {
        specialization.push_str("#define TI_CONNECTION_PROFILE 1\n");
    }
    if distant {
        specialization.push_str("#define TI_DISTANT 1\n");
    }
    if cdf_tree {
        specialization.push_str("#define TI_CDF_TREE 1\n");
    }
    specialization.push_str("#define TI_FULL_PATH 1\n");
    if raw_single_dispatch {
        specialization.push_str("#define TI_RAW_SINGLE_DISPATCH 1\n");
        if raw_vertex_keys {
            specialization.push_str("#define TI_RAW_VERTEX_KEYS 1\n");
        }
        if glass_profile {
            specialization.push_str("#define TI_GLASS_PROFILE 1\n");
        }
        if albedo_profile {
            specialization.push_str("#define TI_ALBEDO_PROFILE 1\n");
        }
        if compact_path_materials {
            specialization.push_str("#define TI_COMPACT_PATH_MATERIALS 1\n");
        }
        if translation_only_geometry {
            specialization.push_str("#define TI_TRANSLATION_ONLY_GEOMETRY 1\n");
        }
        if sealed_receiver_faces != 0 {
            use std::fmt::Write as _;
            let _ = writeln!(
                specialization,
                "#define TI_SEALED_RECEIVER_FACES {sealed_receiver_faces}u"
            );
        }
    }
    let header = resident::routed_prelude(
        ROUTES,
        &format!(
            "{}#define TI_LOCAL {}\n#define TI_LOCAL_SINGLE {}\n#define TI_LOCAL_RESUME {}\n#define TI_LOCAL_SIDE {}u\n#define TI_ROULETTE {}\n#define TI_SINGLE_SOLID {}\n#define TI_AREA_ONLY {}\n#define TI_SINGLE_LIGHT {}\n#define TI_SKY_ONLY {}\n#define TI_COMPACT {}\n#define TI_VCM {}\n#define TI_ALLOCATE {}\n#define TI_VARIANCE {}\n#define TI_EMIT {}\n#define TI_PHOTONS {}\n#define TI_BLUE_PATH {}\n#define TI_GUIDING {}\n#define TI_PREFIX 4\n#define TI_INTEGRATE 1\n#define TI_NO_MAPS {}\n#define TI_SURFACE_ONLY {}\n#define TI_SIGNALS {}\n{}\n{}\n{}\n{}\n{}",
            specialization,
            u32::from(queued),
            u32::from(local_single || guide_draw == GuideDraw::First),
            u32::from(pass == Pass::LocalResume),
            LOCAL_SIDE,
            // Reconstructed seeds follow the same compensated roulette as
            // regular pixels. SHaRC and general updates retain full suffixes.
            u32::from(roulette && (pass != Pass::FrameSeed || reconstruct)),
            u32::from(single_solid),
            u32::from(area_only),
            u32::from(matches!(
                lights,
                LightSelection::AtMostOne | LightSelection::SkyOnly
            )),
            u32::from(lights == LightSelection::SkyOnly),
            u32::from(compact),
            u32::from(vcm),
            u32::from(allocate),
            u32::from(adaptive),
            u32::from(emit),
            u32::from((photons && !vcm) || emit),
            u32::from(blue),
            u32::from(guided),
            u32::from(layout.pages == 0),
            u32::from(!volume),
            u32::from(split),
            format_args!(
                "{}\n{}\n{}\n",
                super::QUERY,
                point_program.and_then(|s| s.emission).unwrap_or_default(),
                point_program.map(|s| s.path).unwrap_or_default()
            ),
            super::material::PATH_SURFACE,
            super::light_distribution::ADDRESS,
            super::paths::PATH_LIBRARY,
            concat!(
                "\n#if TI_COMPACT\n",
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
                include_str!("../../../../shaders/sampling/scene/signals.hlsli"),
                include_str!("../../../../shaders/sampling/scene/vcm.hlsli"),
                include_str!("../../../../shaders/sampling/scene/photon.hlsli"),
                include_str!("../../../../shaders/sampling/scene/world_key.hlsli"),
                include_str!("../../../../shaders/sampling/scene/guiding.hlsli"),
                include_str!("../../../../shaders/sampling/scene/motion.hlsli"),
                include_str!("../../../../shaders/sampling/scene/rtxpt_guides.hlsli"),
                include_str!("../../../../shaders/sampling/scene/continuation.hlsli"),
                include_str!("../../../../shaders/sampling/scene/local_continuation.hlsli"),
                "\n#if !TI_EMIT\n",
                "\n#if TI_FRAME_CACHE\n",
                include_str!("../../../../shaders/sampling/scene/frame_cache.hlsli"),
                "\n#if TI_SHARC\n",
                include_str!("../../../../shaders/sampling/scene/sharc_grid.hlsli"),
                include_str!("../../../../shaders/sampling/scene/sharc.hlsli"),
                "\n#endif\n",
                "\n#endif\n",
                "\n#if TI_NRC\n",
                include_str!("../../../../shaders/sampling/scene/nrc_record.hlsli"),
                include_str!("../../../../shaders/sampling/scene/nrc.hlsli"),
                "\n#endif\n",
                "\n#if TI_LAYERS\n",
                include_str!("../../../../shaders/sampling/scene/path_layers.hlsli"),
                "\n#endif\n",
                include_str!("../../../../shaders/sampling/scene/outgoing.hlsli"),
                include_str!("../../../../shaders/sampling/scene/reference.hlsli"),
                include_str!("../../../../shaders/sampling/scene/hit_dispatch.hlsli"),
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
        if hit && pass == Pass::LocalResume {
            Launch::HitGeneration
        } else if raygen {
            Launch::RayGeneration
        } else if sharc_update && !prepare_guides {
            Launch::BufferUpdate
        } else {
            Launch::Compute("")
        },
        if allocate {
            "p.x*=2u; if(all(p<settings.region.xy)){ti_allocate(p);} }"
        } else if emit {
            "if(all(p<settings.region.xy)){float4 v=ti_emit_photon(p);TI_STORE(p,v);} }"
        } else {
            include_str!("../../../../shaders/sampling/scene/reference_dispatch.hlsli")
        },
        layout,
    )?;
    // The short-depth single-volume variant can fault on Vulkan as a
    // shader object after a palette change. Use a compute pipeline for
    // the same SPIR-V. Local uses a separate entry body.
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    let shader_object = standalone && (local || !single_solid);
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    if shader_object || raygen {
        let mut pipeline = pipeline;
        for step in std::rc::Rc::make_mut(&mut pipeline.passes) {
            if let crate::shared::shader::ShaderKernelCode::Source { execution, .. } =
                &mut step.kernel.code
            {
                use crate::native::runtime::program_shader::KernelExecution;
                *execution = if reorder {
                    KernelExecution::ReorderableRayGeneration
                } else if raygen {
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
            tuning: super::super::PathTuning::default().variant(false, false, false),
            point_program: None,
            reference_window: false,
            reference_probe: false,
            surface_hits: false,
            inline_path: false,
            frame_cache: None,
            nrc: false,
            layers: false,
            nee_feedback: false,
            sky_patches: false,
            flat_sky: false,
            nee_segment_footprint: false,
            tile_record: false,
            film_single: false,
            filtered_path: false,
            adaptive: true,
            compact: false,
            blue: false,
            rtxpt: true,
            sparse_lighting: false,
            prepare_guides: false,
            stratify_glass: false,
            guided: true,
            signals: Signals::Split,
            volume: true,
            open_only: false,
            single_solid: false,
            glass_profile: false,
            albedo_profile: false,
            compact_path_materials: false,
            translation_only_geometry: false,
            raw_vertex_keys: false,
            sealed_receiver_faces: 0,
            standalone: false,
            fused: false,
            entry: PathEntry::Compute,
            reorder_resume: false,
            hit_resume: false,
            fixed_level_queue: false,
            vertex_fetch: VertexFetch::General,
            progressive: true,
            opaque: false,
            thin_direct: false,
            diffuse_only_transmission: false,
            distant: false,
            single_sun: false,
            standard: false,
            base_map_only: false,
            linear_maps: false,
            point_maps: false,
            point_color: false,
            point_dielectric: false,
            directional_analytics: false,
            core_maps: false,
            core_repeat: false,
            simple_lobes: false,
            no_scattering: false,
            scattering_guides: false,
            punctual_volume_spots: false,
            linear_repeat: false,
            linear_page: false,
            rough_base: false,
            white_specular: false,
            terminal_visibility: false,
            masks: MaskSampling::General,
            area_only: false,
            mesh_lights_only: false,
            ies_profiles: false,
            cdf_tree: false,
            lights: LightSelection::NeeAt,
            roulette: false,
            local_rows: 0,
            local_single: false,
            guide_draw: GuideDraw::Standard,
            photons: true,
            vcm: false,
        }
    }

    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    #[test]
    fn path_layers_are_absent_until_requested() {
        let size = [83, 47];
        let (layout, _) = cutout_fixture(NativeBackend::Dx12, Signals::Color, size);
        for layers in [false, true] {
            let f = Features {
                layers,
                local_single: true,
                local_rows: 1,
                prepare_guides: true,
                signals: Signals::Color,
                adaptive: false,
                photons: false,
                guided: false,
                ..full_features()
            };
            for pass in [Pass::CameraGuides, Pass::Integrate, Pass::LocalResume] {
                let program = kernel(size, layout, f, pass).unwrap();
                let bindings = &program.passes[0].kernel.bindings;
                assert_eq!(
                    bindings.iter().any(|b| b.name == "path_layers"),
                    layers && pass != Pass::CameraGuides
                );
            }
        }
    }
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    #[test]
    fn nrc_records_only_bind_to_path_writers() {
        let size = [83, 47];
        let (layout, _) = cutout_fixture(NativeBackend::Dx12, Signals::Color, size);
        let f = Features {
            area_only: true,
            sky_patches: true,
            local_single: true,
            local_rows: 1,
            core_maps: true,
            no_scattering: true,
            nee_feedback: true,
            signals: Signals::Color,
            adaptive: false,
            photons: false,
            guided: false,
            prepare_guides: true,
            entry: PathEntry::RayGeneration,
            hit_resume: true,
            nrc: true,
            ..full_features()
        };
        for pass in [Pass::CameraGuides, Pass::Integrate, Pass::LocalResume] {
            let program = kernel(size, layout, f, pass).unwrap();
            let mut batch = crate::native::runtime::compute::ComputeBatch::new();
            crate::native::runtime::program_shader::pipeline::prewarm(&mut batch, &program, false);
            let crate::shared::shader::ShaderKernelCode::Source { native, .. } =
                &program.passes[0].kernel.code
            else {
                unreachable!()
            };
            let src = native.get().unwrap();
            assert_eq!(
                src.interface_bindings
                    .iter()
                    .any(|b| b.name == "nrc_records"),
                pass != Pass::CameraGuides
            );
        }
    }

    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    #[test]
    fn hit_execution_pairs_a_complete_queue_with_its_consumer() {
        let size = [83, 47];
        let (layout, _) = cutout_fixture(NativeBackend::Dx12, Signals::Color, size);
        let f = Features {
            area_only: true,
            sky_patches: true,
            local_single: true,
            local_rows: 1,
            core_maps: true,
            no_scattering: true,
            nee_feedback: true,
            signals: Signals::Color,
            adaptive: false,
            photons: false,
            guided: false,
            prepare_guides: true,
            entry: PathEntry::RayGeneration,
            hit_resume: true,
            ..full_features()
        };
        assert!(f.can_queue_rays(layout));
        assert_eq!(f.local_stride(layout), 184);
        // A level-zero open interface needs neither a medium stack nor a
        // texture footprint. Keep its exact contact and MIS direction.
        let open = Features {
            open_only: true,
            point_maps: true,
            sky_patches: false,
            ..f
        };
        assert!(open.can_queue_rays(layout));
        assert_eq!(open.local_stride(layout), 116);
        for other in [
            Features {
                open_only: false,
                ..open
            },
            Features {
                point_maps: false,
                ..open
            },
            Features {
                local_single: false,
                ..open
            },
            Features {
                layers: true,
                ..open
            },
            Features { nrc: true, ..open },
            Features {
                nee_segment_footprint: true,
                ..open
            },
        ] {
            assert!(!other.can_queue_rays(layout));
        }
        assert_eq!(
            Features {
                hit_resume: false,
                ..f
            }
            .local_stride(layout),
            224
        );
        // Every 8x8 resume group starts with 64 contiguous pixel IDs.
        // Check the last padded tile too. SER can permute all 64 owners.
        let stride = f.local_stride(layout);
        assert_eq!(LOCAL_SIDE % 8, 0);
        assert_eq!(stride * 64 % 256, 0);
        let side_bytes = 8 * 4 + 4 * 12 + 20;
        let per_tile = LOCAL_SIDE.pow(2);
        let tiles = local_grid(size)[0];
        let mut used = vec![false; (tiles * per_tile * stride / 4) as usize];
        let mut claim = |start: u32, bytes: u32| {
            assert_eq!(start % 4, 0);
            for word in start / 4..(start + bytes) / 4 {
                assert!(!std::mem::replace(&mut used[word as usize], true));
            }
        };
        for rank in 0..tiles * per_tile {
            let base = rank / per_tile * per_tile * stride;
            let slot = base + ((rank % per_tile) & !63) * 84 + (rank & 63) * 4;
            let group = slot & !255;
            let lane = (slot & 255) / 4;
            claim(slot, 4);
            for plane in 0..5 {
                claim(group + 256 + (plane * 64 + lane) * 16, 16);
            }
            let tile = slot / (per_tile * stride) * (per_tile * stride);
            let index = (slot - tile) / (84 * 64) * 64 + lane;
            assert_eq!(index, rank % per_tile);
            claim(tile + per_tile * 84 + index * side_bytes, side_bytes);
        }
        assert!(used.into_iter().all(|word| word));
        for other in [
            // The hit queue reconstructs the entire IOR stack from instance
            // rows. Neither varying IORs nor a single physical stack slot
            // satisfy that representation.
            Features {
                core_maps: false,
                ..f
            },
            Features {
                single_solid: true,
                ..f
            },
            Features {
                area_only: false,
                ..f
            },
            Features {
                no_scattering: false,
                ..f
            },
            Features {
                entry: PathEntry::Compute,
                ..f
            },
            Features {
                local_single: false,
                ..f
            },
            Features {
                rough_base: true,
                ..f
            },
            Features {
                nee_feedback: false,
                ..f
            },
            Features {
                sparse_lighting: true,
                ..f
            },
            Features {
                linear_maps: true,
                ..f
            },
            Features {
                sky_patches: false,
                ..f
            },
        ] {
            assert!(!other.can_queue_rays(layout));
        }
        for (reorder_resume, vertex_fetch) in [
            (false, VertexFetch::General),
            (false, VertexFetch::Rigid32),
            (true, VertexFetch::Rigid32),
            (true, VertexFetch::Mixed32),
            (true, VertexFetch::General),
        ] {
            for pass in [Pass::CameraGuides, Pass::Integrate, Pass::LocalResume] {
                let program = kernel(
                    size,
                    layout,
                    Features {
                        reorder_resume,
                        vertex_fetch,
                        ..f
                    },
                    pass,
                )
                .unwrap();
                let mut batch = crate::native::runtime::compute::ComputeBatch::new();
                crate::native::runtime::program_shader::pipeline::prewarm(
                    &mut batch, &program, false,
                );
                let crate::shared::shader::ShaderKernelCode::Source { native, .. } =
                    &program.passes[0].kernel.code
                else {
                    unreachable!()
                };
                let source = native.get().unwrap();
                let text = source.text(false).unwrap();
                assert_eq!(
                    text.contains("#define TI_BASIC_VERTEX 1"),
                    vertex_fetch != VertexFetch::General
                );
                assert_eq!(
                    text.contains("#define TI_UNIFORM_POSE_STRIDE 1"),
                    vertex_fetch != VertexFetch::General
                );
                assert_eq!(
                    text.contains("#define TI_HIT_QUEUE 1"),
                    pass != Pass::CameraGuides
                );
                if pass != Pass::CameraGuides {
                    assert!(text.contains("Store4(ti_payload_address(slot,i)"));
                    assert!(text.contains("Load4(ti_payload_address(local_address,i)"));
                    assert!(text.contains("ti_side_address(local_address)"));
                    assert!(text.contains("ti_side_address(slot)"));
                    assert!(text.contains("#define TI_HIT_STRIDE 184u"));
                    assert!(text.contains("path_state.Store(addr+j*4u,media.ids[j])"));
                    assert!(text.contains("m.ids[j]=path_state.Load(address+j*4u)"));
                }
                assert_eq!(
                    text.contains("#define TI_HIT_DRIVEN 1"),
                    pass == Pass::LocalResume
                );
                assert_eq!(
                    source.entry.as_ref() == "sampling_hit",
                    pass == Pass::LocalResume
                );
                assert_eq!(
                    text.contains("MaybeReorderThread"),
                    reorder_resume && pass == Pass::LocalResume
                );
            }
        }
    }
    #[test]
    fn orca_reconstruction_requires_owned_full_rate_guide_records() {
        use super::super::radiance::RadianceCache;
        let size = [17, 9];
        let grid = |cache: RadianceCache| cache.frame_seeds(size).unwrap().unwrap().grid(size);
        let orca = RadianceCache::Native.with_orca(true);
        let f = Features {
            frame_cache: Some(grid(orca)),
            prepare_guides: true,
            local_single: true,
            local_rows: 1,
            core_maps: true,
            simple_lobes: true,
            no_scattering: true,
            nee_feedback: true,
            signals: Signals::Color,
            adaptive: false,
            photons: false,
            guided: false,
            ..full_features()
        };
        assert!(f.orca_reconstruction());
        for other in [
            Features {
                frame_cache: None,
                ..f
            },
            Features {
                frame_cache: Some(grid(orca.with_sharc(true))),
                ..f
            },
            Features {
                frame_cache: Some(grid(RadianceCache::Sharc)),
                ..f
            },
            Features {
                prepare_guides: false,
                ..f
            },
            Features {
                sparse_lighting: true,
                ..f
            },
            Features {
                simple_lobes: false,
                ..f
            },
            Features {
                local_single: false,
                ..f
            },
            Features {
                nee_feedback: false,
                ..f
            },
        ] {
            assert!(!other.orca_reconstruction());
        }
    }

    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    #[test]
    fn camera_guide_strata_keep_hit_execution_and_consistent_queue_strides() {
        use super::super::PathSampling;
        let (layout, _) = cutout_fixture(NativeBackend::Dx12, Signals::Color, [83, 47]);
        let eligible = Features {
            local_rows: 1,
            core_maps: true,
            no_scattering: true,
            nee_feedback: true,
            area_only: true,
            sky_patches: true,
            signals: Signals::Color,
            adaptive: false,
            photons: false,
            guided: false,
            entry: PathEntry::RayGeneration,
            hit_resume: true,
            ..full_features()
        };
        // Changing SPP used to send both passes back through the generic
        // compute integrator even on devices with a complete hit pipeline.
        for (count, expected) in [
            (2, GuideDraw::Second),
            (3, GuideDraw::Remaining),
            (8, GuideDraw::Remaining),
        ] {
            let mut f = eligible;
            f.plan_camera_guides(3, count, PathSampling::Stratified, 1);
            assert!(f.prepare_guides && f.can_queue_rays(layout));
            assert_eq!(f.guide_draw, expected);
            let first = Features {
                guide_draw: GuideDraw::First,
                ..f
            };
            assert_eq!(first.local_stride(layout), f.local_stride(layout));
            assert_eq!(first.local_stride(layout), 184);
            for draw in [first, f] {
                let cs = Features {
                    entry: PathEntry::Compute,
                    hit_resume: false,
                    ..draw
                };
                assert!(cs.can_prepare_guides(3) && !cs.can_queue_rays(layout));
                assert_eq!(cs.local_stride(layout), 224);
            }
        }
        for (mut f, instances, sampling, branches) in [
            (eligible, 0x8000, PathSampling::Stratified, 1),
            (eligible, 3, PathSampling::Independent, 1),
            (eligible, 3, PathSampling::Adaptive, 1),
            (eligible, 3, PathSampling::Stratified, 2),
            (
                Features {
                    sparse_lighting: true,
                    ..eligible
                },
                3,
                PathSampling::Stratified,
                1,
            ),
            (
                Features {
                    signals: Signals::Split,
                    ..eligible
                },
                3,
                PathSampling::Stratified,
                1,
            ),
            (
                Features {
                    nrc: true,
                    ..eligible
                },
                3,
                PathSampling::Stratified,
                1,
            ),
        ] {
            f.plan_camera_guides(instances, 2, sampling, branches);
            assert!(!f.prepare_guides && !f.can_queue_rays(layout));
            assert_eq!(f.guide_draw, GuideDraw::Standard);
        }
    }

    #[test]
    fn camera_guide_second_vertex_matches_the_progressive_net_on_gpu() {
        use super::super::super::{Domain, SamplingDevice, program, sequence};
        let Some(ctx) = context() else { return };
        let d = SamplingDevice::new(&ctx);
        let extent = [64, 13];
        let header = resident::routed_prelude(
            ROUTES,
            concat!(
                "\n#define TI_INTEGRATE 1\n#define TI_PROGRESSIVE 1\n",
                "#define TI_HIT_QUEUE 1\n#define TI_MULTI_GUIDES 1\n#define TI_GUIDE_PAIR 1\n",
                "#undef TI_RAW\n#define TI_RAW(n) ((n)==25u ? uint4(settings.features.x,0,0,0) : settings.layout_info)\n",
                "// TI_SCENE_FUNCTIONS\n",
                include_str!("../../../../shaders/sampling/scene/path_sample.hlsli")
            ),
        );
        let program = program::kernel(
            extent,
            &[],
            &header,
            "",
            "if(all(p<settings.region.xy)){
                uint column=p.x&3u;
                uint domain=settings.options.w+column;
                float2 fast=ti_vertex_sample(p,domain,column,settings.features.y,1u,settings.region.w);
                float2 full=ti_path_sample(p,domain,settings.features.y,1u);
                TI_STORE(p,float4(fast,full));
            } }",
        ).unwrap();
        let image = resident::texture(&d, extent).unwrap();
        let mut cfg = resident::params(extent);
        let domains = [
            Domain::LightChoice,
            Domain::LightSurface,
            Domain::ScatterChoice,
            Domain::ScatterDirection,
        ];
        for (frame, bounce, seed) in [(0u32, 0, 42), (57, 2, 0), (u32::MAX, 31, 0x8370_1115)] {
            cfg[0][3] = frame;
            cfg[1] = [seed, 1, ROUTES.packed(), domains[0] as u32];
            cfg[4] = domains.map(|s| sequence::address_key(seed, s, bounce, 0));
            cfg[5] = [sequence::pascal(frame.reverse_bits()), bounce, 2, 1];
            resident::step(&d, &program, &cfg, &[], &image)
                .unwrap()
                .wait()
                .unwrap();
            let samples = d.read_f32(&image).unwrap();
            assert_ne!(samples[0], samples[1]);
            for sample in samples {
                assert_eq!(sample[..2], sample[2..]);
            }
        }
    }

    #[test]
    fn camera_guide_preparation_requires_a_single_draw_and_lossless_stack() {
        let f = Features {
            local_single: true,
            local_rows: 1,
            core_maps: true,
            no_scattering: true,
            nee_feedback: true,
            signals: Signals::Color,
            adaptive: false,
            photons: false,
            guided: false,
            ..full_features()
        };
        for sparse_lighting in [true, false] {
            let f = Features {
                sparse_lighting,
                ..f
            };
            // The sentinel is zero. The final live ID plus one must fit.
            assert!(f.can_prepare_guides(0x7fff));
            assert!(!f.can_prepare_guides(0x8000));
            for other in [
                Features {
                    local_single: false,
                    ..f
                },
                Features { local_rows: 0, ..f },
                Features { volume: false, ..f },
                Features {
                    core_maps: false,
                    ..f
                },
                Features {
                    no_scattering: false,
                    ..f
                },
                Features {
                    single_solid: true,
                    ..f
                },
                Features {
                    open_only: true,
                    ..f
                },
                Features { rtxpt: false, ..f },
                Features {
                    nee_feedback: false,
                    ..f
                },
                Features {
                    adaptive: true,
                    ..f
                },
                Features {
                    signals: Signals::Split,
                    ..f
                },
                Features { compact: true, ..f },
            ] {
                assert!(!other.can_prepare_guides(2));
            }
        }
    }

    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    #[test]
    fn camera_guide_queue_preserves_bands_and_launches_only_lighting_as_rays() {
        use crate::native::runtime::program_shader::{KernelExecution, pipeline};
        let size = [83, 47];
        let (layout, _) = cutout_fixture(NativeBackend::Dx12, Signals::Color, size);
        let mut f = Features {
            local_single: true,
            local_rows: 1,
            core_maps: true,
            no_scattering: true,
            nee_feedback: true,
            signals: Signals::Color,
            adaptive: false,
            photons: false,
            guided: false,
            ..full_features()
        };
        f.prepare_guides = f.can_prepare_guides(3);
        assert!(f.prepare_guides);
        assert_eq!(f.local_size(size), [120, 40]);
        for pass in [Pass::CameraGuides, Pass::Integrate, Pass::LocalResume] {
            let source = |entry, reorder_resume| {
                let features = Features {
                    entry,
                    reorder_resume,
                    ..f
                };
                assert!(features.uses_local_queue());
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
            let cs = source(PathEntry::Compute, false);
            let rt = source(PathEntry::RayGeneration, false);
            let ser = source(PathEntry::RayGeneration, true);
            assert_eq!(cs.execution, KernelExecution::Compute);
            let lighting = pass != Pass::CameraGuides;
            assert_eq!(rt.execution == KernelExecution::RayGeneration, lighting);
            assert_eq!(cs.key != rt.key, lighting);
            assert_eq!(ser.key != rt.key, pass == Pass::LocalResume);
            assert_eq!(
                ser.execution == KernelExecution::ReorderableRayGeneration,
                pass == Pass::LocalResume
            );
            for shader in [&cs, &rt, &ser] {
                let text = shader.text(false).unwrap();
                assert_eq!(
                    text.contains("MaybeReorderThread"),
                    shader.execution == KernelExecution::ReorderableRayGeneration
                );
                assert_eq!(
                    text.contains("#define TI_RAYGEN_QUEUE 1"),
                    shader.execution.is_ray_generation()
                );
                assert!(!text.contains("#define TI_FUSED_LOCAL 1"));
                for name in ["path_state", "local_counts"] {
                    assert_eq!(
                        shader.interface_bindings.iter().any(|b| b.name == name),
                        lighting
                    );
                }
            }
        }
    }

    fn cutout_fixture(api: NativeBackend, signals: Signals, size: [u32; 2]) -> (Layout, Features) {
        let layout = Layout {
            meshes: 4,
            clustered: false,
            grouped: false,
            organized: false,
            software: false,
            masks: 1,
            pages: 1,
            opacity: true,
            nee_exclusions: false,
            transport_masks: false,
        };
        let mut f = Features {
            signals,
            rtxpt: false,
            local_single: signals == Signals::Color,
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
            lights: LightSelection::NeeAt,
            single_sun: true,
            distant: true,
            inline_path: true,
            terminal_visibility: true,
            diffuse_only_transmission: true,
            ..full_features()
        };
        f.plan_local_queue(api, layout, local_grid(size), u32::MAX)
            .unwrap();
        (layout, f)
    }

    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    #[test]
    fn raw_single_dispatch_preserves_queue_fallbacks() {
        use crate::native::runtime::program_shader::KernelExecution;
        let size = [83, 47];
        let (layout, _) = cutout_fixture(NativeBackend::Dx12, Signals::Color, size);
        let layout = Layout {
            opacity: false,
            masks: 0,
            pages: 0,
            ..layout
        };
        let queued = Features {
            adaptive: false,
            area_only: true,
            guided: false,
            local_rows: 1,
            local_single: true,
            photons: false,
            progressive: false,
            rtxpt: false,
            signals: Signals::Color,
            standard: true,
            ..full_features()
        };
        let dx12 = NativeBackend::Dx12;
        let vulkan = NativeBackend::Vulkan;
        let textured = Layout {
            opacity: true,
            masks: 1,
            pages: 1,
            ..layout
        };
        let feedback = Features {
            area_only: false,
            nee_feedback: true,
            ..queued
        };
        assert!(queued.can_keep_raw_paths(dx12, layout, true));
        assert!(!queued.can_keep_raw_paths(vulkan, layout, true));
        assert!(feedback.can_keep_raw_paths(vulkan, textured, true));
        assert!(!feedback.can_keep_raw_paths(vulkan, textured, false));
        assert!(!feedback.can_keep_raw_paths(dx12, textured, true));
        assert!(
            !Features {
                thin_direct: true,
                ..feedback
            }
            .can_keep_raw_paths(vulkan, textured, true)
        );
        assert!(!queued.can_keep_raw_paths(
            dx12,
            Layout {
                opacity: true,
                ..layout
            },
            true
        ));
        assert!(!queued.can_keep_raw_paths(dx12, Layout { pages: 1, ..layout }, true));
        assert!(!queued.can_keep_raw_paths(dx12, layout, false));
        assert!(
            !Features {
                local_single: false,
                ..queued
            }
            .can_keep_raw_paths(dx12, layout, true)
        );
        assert!(
            !Features {
                rtxpt: true,
                ..queued
            }
            .can_keep_raw_paths(dx12, layout, true)
        );
        for (features, layout) in [(queued, layout), (feedback, textured)] {
            let single = Features {
                local_rows: 0,
                entry: PathEntry::RayGeneration,
                ..features
            };
            assert!(!single.uses_local_queue());
            let pipeline = kernel(size, layout, single, Pass::Integrate).unwrap();
            let pass = &pipeline.passes[0];
            let crate::shared::shader::ShaderKernelCode::Source { execution, .. } =
                &pass.kernel.code
            else {
                panic!("missing raw RayGen source");
            };
            assert_eq!(*execution, KernelExecution::RayGeneration);
            assert!(
                !pass
                    .kernel
                    .bindings
                    .iter()
                    .any(|binding| binding.name == "path_state")
            );
        }
    }

    #[test]
    fn filtered_path_keeps_unsupported_draws_and_medium_stacks_out_of_fusion() {
        use super::super::{PathSampling, TransportMode, TransportSettings};
        let layout = Layout {
            meshes: 2,
            clustered: false,
            grouped: false,
            organized: false,
            software: false,
            masks: 0,
            pages: 0,
            opacity: false,
            nee_exclusions: false,
            transport_masks: false,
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
        let split = Features {
            rtxpt: false,
            signals: Signals::Split,
            ..base
        };
        let custom = plan(split, layout, draw, fixed, 1);
        assert!(custom.filtered_path && custom.film_single && !custom.uses_local_queue());
        let mut multi = draw;
        multi.rays.samples = 2;
        for excluded in [
            plan(base, layout, multi, fixed, 1),
            plan(base, Layout { pages: 1, ..layout }, draw, fixed, 1),
            plan(
                base,
                layout,
                TransportSettings {
                    mode: TransportMode::Reference,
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
                    rtxpt: false,
                    signals: Signals::Color,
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
    fn filtered_path_distant_lights_preserve_rtxpt_outputs_without_a_queue() {
        use super::super::{PathSampling, TransportSettings};
        use crate::native::runtime::program_shader::{dxc, pipeline};
        let size = [1919, 1079];
        let layout = Layout {
            meshes: 2,
            clustered: false,
            grouped: false,
            organized: false,
            software: false,
            masks: 0,
            pages: 1,
            opacity: false,
            nee_exclusions: false,
            transport_masks: false,
        };
        let mut f = Features {
            signals: Signals::Color,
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
            f.fused = ray_generation;
            f.entry = if ray_generation {
                PathEntry::RayGeneration
            } else {
                PathEntry::Compute
            };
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
            assert!(has("prior_pose") && has("secondary_out"));
            assert!(!has("film_signals") && !has("feedback_out") && !has("prior_signals"));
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

    #[test]
    fn local_path_pixel_and_instance_must_fit_the_short_record() {
        let dx = NativeBackend::Dx12;
        let (layout, mut f) = cutout_fixture(dx, Signals::Color, [1919, 1079]);
        f.inline_path = true;
        assert!(f.can_pack_tile(dx, 1 << 20));
        assert!(!f.can_pack_tile(dx, (1 << 20) + 1));
        assert!(!f.can_pack_tile(NativeBackend::Vulkan, 1));
        f.tile_record = true;
        assert_eq!(f.local_stride(layout), 52);
        f.inline_path = false;
        assert!(!f.can_pack_tile(dx, 1));
    }

    #[test]
    fn single_cutout_path_requires_a_complete_one_sample_output() {
        let size = [1919, 1079];
        for api in [NativeBackend::Vulkan, NativeBackend::Dx12] {
            for signals in [Signals::Color, Signals::Split] {
                let (_, f) = cutout_fixture(api, signals, size);
                assert_eq!(f.single_cutout_path(), signals == Signals::Color);
                assert!(f.uses_local_queue());
                let wrong_motion = Features {
                    rtxpt: !f.rtxpt,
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
        let (_, f) = cutout_fixture(NativeBackend::Dx12, Signals::Color, size);
        // Inline diffuse continuations carry the short roulette record.
        assert!(
            Features {
                roulette: true,
                ..f
            }
            .single_cutout_path()
        );
        for other in [
            Features {
                terminal_visibility: false,
                ..f
            },
            Features {
                roulette: true,
                diffuse_only_transmission: false,
                ..f
            },
            Features { volume: true, ..f },
            Features { compact: true, ..f },
            Features {
                inline_path: false,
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
    fn frame_cache_sharc_update_has_no_output_in_a_ray_generation_view() {
        use super::super::radiance::RadianceCache;
        use crate::native::runtime::program_shader::{KernelExecution, dxc, pipeline};

        let size = [1920, 1080];
        let (layout, mut features) = cutout_fixture(NativeBackend::Vulkan, Signals::Color, size);
        features.fused = true;
        features.entry = PathEntry::RayGeneration;
        let grid = RadianceCache::Sharc
            .frame_seeds(size)
            .unwrap()
            .unwrap()
            .grid(size);
        features.frame_cache = Some(grid);
        let program = kernel(grid.extent, layout, features, Pass::FrameSeed).unwrap();
        let mut batch = crate::native::runtime::compute::ComputeBatch::new();
        pipeline::prewarm(&mut batch, &program, false);
        let crate::shared::shader::ShaderKernelCode::Source { native, .. } =
            &program.passes[0].kernel.code
        else {
            unreachable!()
        };
        let src = native.get().unwrap();
        assert_eq!(src.execution, KernelExecution::Compute);
        let has = |name| src.interface_bindings.iter().any(|b| b.name == name);
        assert!(has("frame_grid") && !has("dst"));
        dxc::compile_batch(&[src], "spirv").unwrap();
    }

    #[cfg(feature = "vulkan")]
    #[test]
    fn local_fusion_preserves_each_output_without_a_queue() {
        use crate::native::runtime::program_shader::{KernelExecution, dxc, pipeline};
        let size = [1919, 1079];
        for signals in [Signals::Color, Signals::Split] {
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
            if signals == Signals::Split {
                // A plugin may read adjacent pixels. Its camera hits always come
                // from visibility, even when the lighting itself can fuse.
                assert!(f.inline_ray_grid(size).is_none());
                assert!(kernel(size, layout, f, Pass::Integrate).is_err());
                f.inline_path = false;
                f.single_sun = false;
                f.fixed_level_queue = false;
                f.plan_filtered_path(
                    layout,
                    super::super::TransportSettings::default(),
                    super::super::PathSampling::Stratified,
                    1,
                );
                assert!(f.distant_path());
            }
            assert_eq!(f.inline_ray_grid(size), Some([1920, 1080]));
            assert_eq!(f.inline_ray_grid([1921, 1081]), Some([1928, 1088]));
            assert_eq!(f.inline_ray_grid([u32::MAX, 1081]), None);
            let queued = f.uses_local_queue();
            assert_eq!(queued, signals == Signals::Color);
            if queued {
                let resume = source(Pass::LocalResume, f);
                assert_eq!(resume.execution, KernelExecution::Compute);
            }
            let producer = source(Pass::Integrate, f);
            f.fused = true;
            assert!(!f.uses_local_queue());
            let compute = source(Pass::Integrate, f);
            assert_eq!(compute.execution, KernelExecution::Compute);
            assert!(
                compute
                    .text(false)
                    .unwrap()
                    .contains("#define TI_FUSED_LOCAL 1")
            );
            f.entry = PathEntry::RayGeneration;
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
            assert_eq!(expected.len() + 2 * usize::from(queued), before);
            assert_eq!(
                expected
                    .iter()
                    .any(|(name, _)| name.as_str() == "film_signals"),
                signals == Signals::Split
            );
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
            organized: false,
            software: false,
            masks: 0,
            pages: 0,
            opacity: false,
            nee_exclusions: false,
            transport_masks: false,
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
            lights: LightSelection::NeeAt,
            area_only: false,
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
        }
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
        // RR reuses the compact cone record. A generic color consumer
        // without RR still needs the full first-surface record.
        assert_eq!(sun.local_stride(mapped), 112);
        sun.rtxpt = false;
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
        // A resumed hit with NEE-AT and no analytic panels needs its MIS
        // density but no receiver geometry. Free flight is independent.
        let mut mesh = Features {
            lights: LightSelection::NeeAt,
            nee_feedback: true,
            area_only: true,
            no_scattering: true,
            ..f
        };
        assert_eq!(mesh.local_stride(layout), 224);
        mesh.no_scattering = false;
        assert_eq!(mesh.local_stride(layout), 240);
        mesh.area_only = false;
        assert_eq!(mesh.local_stride(layout), 256);
        mesh.area_only = true;
        mesh.nee_feedback = false;
        assert_eq!(mesh.local_stride(layout), 256);
        mesh.no_scattering = true;
        assert_eq!(mesh.local_stride(layout), 240);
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
                organized: false,
                software: false,
                masks,
                pages,
                opacity: masks != 0,
                nee_exclusions: false,
                transport_masks: false,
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
    fn solid_launch_bound_keeps_edges_and_extreme_scales_on_the_full_path() {
        let Some(ctx) = context() else { return };
        let d = super::super::super::SamplingDevice::new(&ctx);
        let size = [8, 1];
        let shader = resident::build(
            size,
            &[],
            concat!(
                "#define TI_SOLID_LAUNCH_BOUND 1\n",
                include_str!("../../../../shaders/sampling/scene/launch_offset.hlsli")
            ),
            "",
            "if(any(p>=settings.region.xy))return;
             float3 e=float3(1,0,0),f=float3(0,1,0);
             float3 w=float3(0.5f,0.25f,0.25f),position=float3(0,0,1);
             if(p.x==1u)w=float3(0.75f,1e-8f,0.25f); // Near the side.
             if(p.x==2u)f=float3(1,1e-7f,0); // Sliver.
             if(p.x==3u)position.z=1e8f; // Large translation.
             if(p.x==4u)f=e; // Degenerate triangle.
             if(p.x==5u)position.z=1e-20f; // Squared radius underflows.
             if(p.x==6u)f=-f; // Opposite winding.
             if(p.x==7u)w=float3(2.98023224e-8f,0.5f,0.49999997f); // Across the diagonal.
             bool use_offset=ti_solid_launch_interior(position,w,e,f,cross(e,f));
             TI_STORE(p,float4(use_offset?1.0f:0.0f,0,0,1));
             }",
        )
        .unwrap();
        let output = resident::texture(&d, size).unwrap();
        resident::step(&d, &shader, &resident::params(size), &[], &output)
            .unwrap()
            .wait()
            .unwrap();
        let values = d.read_f32(&output).unwrap();
        for (value, expected) in values.iter().zip([1., 0., 0., 0., 0., 0., 1., 0.]) {
            assert_eq!(value[0], expected);
        }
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
        for (w, h, expected) in [(257, 7, 128), (257, 8, 128), (8192, 7, 2048)] {
            let mut rgb = vec![[0.; 3]; w * h];
            rgb[w..w + 128].fill([1.; 3]);
            rgb[3 * w + 195] = [4096.; 3];
            let env =
                super::super::GpuEnvironment::from_latlong(&d, [w as u32, h as u32], &rgb).unwrap();
            let data = d.read_f32(env.distribution(false).unwrap()).unwrap();
            let [_, _, rows, cols] = env.extent.map(|v| v as usize);
            assert_eq!(cols, expected);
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
    fn raw_vertex_keys_match_the_single_sample_stratified_sequence() {
        use super::super::super::{Domain, SamplingDevice, program, sequence::pascal};
        use super::super::reference::vertex_sample_keys;

        let Some(ctx) = context() else { return };
        let device = SamplingDevice::new(&ctx);
        let size = [32, 7];
        let header = resident::routed_prelude(
            ROUTES,
            concat!(
                "#define TI_INTEGRATE 1\n#define TI_RAW_VERTEX_KEYS 1\n",
                "#define TI_REFERENCE_WINDOW 1\n",
                "// TI_SCENE_FUNCTIONS\n",
                include_str!("../../../../shaders/sampling/scene/path_sample.hlsli")
            ),
        );
        let kernel = program::kernel(
            size,
            &["raw_data"],
            &header,
            "",
            "if(any(p>=settings.region.xy))return;
            uint bounce=p.x>>2u, column=p.x&3u;
            uint2 pixel=uint2(p.y,p.y*32771u);
            uint4 domains=uint4(settings.layout_info.xy,asuint(settings.gates.xy));
            uint frame=settings.region.w;
            float2 fast=ti_vertex_sample(pixel,domains[column],column,bounce,0u,frame);
            float2 standard=ti_path_sample_at(pixel,domains[column],bounce,0u,frame);
            TI_STORE(p,float4(fast,standard));
            }",
        )
        .unwrap();
        let image = resident::texture(&device, size).unwrap();
        for (seed, frame, window) in [
            (0, 0u32, [0, 0]),
            (42, 1, [127, 31]),
            (42, 65536, [10, 240]),
            (u32::MAX, u32::MAX, [511, 1023]),
        ] {
            let mut cfg = resident::params(size);
            cfg[0][3] = frame;
            cfg[1] = [seed, 0, ROUTES.packed(), 0];
            cfg[3][..2].copy_from_slice(&[
                Domain::ScatterChoice as u32,
                Domain::ScatterDirection as u32,
            ]);
            cfg[4][..2].copy_from_slice(&[Domain::LightChoice as u32, Domain::LightSurface as u32]);
            cfg[5] = [0, 6, 1, 1];
            let mut raw = vec![[0u32; 4]; 23];
            raw[13][..2].copy_from_slice(&window);
            raw[22][..2].copy_from_slice(&[23, pascal(frame.reverse_bits())]);
            raw.extend((0..=7).map(|bounce| vertex_sample_keys(seed, bounce)));
            let mut batch = crate::NativeShaderBatch::new(&device.context);
            let settings = batch.buffer(bytemuck::bytes_of(&cfg).to_vec()).unwrap();
            let keys = batch.buffer(bytemuck::cast_slice(&raw).to_vec()).unwrap();
            let output = batch.overwrite_texture(&image).unwrap();
            batch.record(&kernel, &[settings, keys, output]).unwrap();
            batch.submit().unwrap().wait().unwrap();
            for (pixel, [x, y, expected_x, expected_y]) in
                device.read_f32(&image).unwrap().into_iter().enumerate()
            {
                assert_eq!([x, y], [expected_x, expected_y], "{frame}:{pixel}");
                assert!((0.0..1.0).contains(&x) && (0.0..1.0).contains(&y));
            }
        }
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
