//! Shader declarations and recording share one ordered list of inputs per stage.
use super::super::{Layout, QUERY, light_distribution, material};
use super::{Result, invalid, pbr};
use crate::ShaderPipeline;
use crate::scene3d::sampling::program::Launch;
use crate::scene3d::sampling::{program::lighting_kernel, resident};
use std::collections::HashMap;
use std::fmt::Write as _;

pub(super) const POOL_SIDE: u32 = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum OpticalPass {
    Unified,
    Reflect,
    Continue,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Pass {
    Samples,
    LocalSamples,
    GBuffer(bool),
    Direct(bool),
    Ambient(bool, bool, bool),
    ProbeFirst,
    Probe(bool),
    RearTransmission,
    Merge,
    RestirGi,
    RestirGiCandidate,
    RestirGiResolve,
    OrcaSharc(bool),
    NrcTrace,
    DiffuseSignal,
    Base { diffuse: bool, indirect: bool },
    Optics(bool, OpticalPass),
    Resolve(bool),
    Compose(bool),
    ComposeGuides(bool, bool),
    Temporal,
    Guides(bool),
    Reconstructed,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Surface {
    #[default]
    General,
    PointColor,
    PointDielectric,
    CoreRepeat,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Cutouts {
    #[default]
    General,
    Point,
    IndexedPoint,
    Block,
    IndexedBlock,
}

/// Only the ID and interface fields are bit packed. The material channels
/// in Tagged and Full have the same precision, including emissive radiance.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum SurfaceLayout {
    #[default]
    Full,
    Tagged,
    Constant,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Proposals {
    #[default]
    Direct,
    ConstantSky,
    Pool,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum LocalLighting {
    #[default]
    Off,
    CompactEmitters,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum FrontProbes {
    #[default]
    Ungrouped,
    Grouped,
    SplitFirstHit,
}
impl FrontProbes {
    pub(super) const fn grouped(self) -> bool {
        !matches!(self, Self::Ungrouped)
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct LightingTypes {
    pub pixel_gi: bool,
    pub nrc_signal: bool,
    pub nrc_checkerboard: bool,
    pub separate_transmission: bool,
    pub gi_continuation_roulette: bool,
    pub proposals: Proposals,
    pub storage: SurfaceLayout,
    pub surface: Surface,
    pub cutouts: Cutouts,
    pub directional: bool,
    pub scattering: bool,
    pub dispersive: bool,
    pub enclosed: bool,
    pub basic_vertices: bool,
    pub ray_generation: bool,
    pub indirect_ray_generation: bool,
    pub local_lighting: LocalLighting,
    pub direct_specular_plane: u8,
    pub adaptive_screen_probes: bool,
    pub adaptive_glass: bool,
    pub front_probes: FrontProbes,
}
impl LightingTypes {
    pub(super) fn for_pass(self, pass: Pass) -> Self {
        if pass == Pass::ProbeFirst {
            return Self {
                storage: self.storage,
                basic_vertices: self.basic_vertices,
                cutouts: self.cutouts,
                surface: self.surface,
                ray_generation: self.ray_generation,
                front_probes: self.front_probes,
                ..Self::default()
            };
        }
        let mut types = if pass.lighting() {
            self
        } else {
            Self::default()
        };
        let surfaces = matches!(
            pass,
            Pass::GBuffer(_)
                | Pass::Probe(_)
                | Pass::RearTransmission
                | Pass::RestirGi
                | Pass::RestirGiCandidate
                | Pass::RestirGiResolve
                | Pass::OrcaSharc(_)
                | Pass::NrcTrace
                | Pass::Optics(..)
        );
        types.pixel_gi = self.pixel_gi
            && matches!(
                pass,
                Pass::Ambient(..) | Pass::Base { indirect: true, .. } | Pass::DiffuseSignal
            );
        types.nrc_signal = self.nrc_signal
            && types.pixel_gi
            && matches!(
                pass,
                Pass::Base { indirect: true, .. } | Pass::DiffuseSignal
            );
        types.nrc_checkerboard =
            self.nrc_checkerboard && matches!(pass, Pass::NrcTrace | Pass::DiffuseSignal);
        types.direct_specular_plane = if matches!(
            pass,
            Pass::Direct(_)
                | Pass::Resolve(true)
                | Pass::Compose(true)
                | Pass::ComposeGuides(true, _)
        ) {
            self.direct_specular_plane
        } else {
            0
        };
        types.separate_transmission = self.separate_transmission
            && matches!(
                pass,
                Pass::Probe(true)
                    | Pass::Optics(_, OpticalPass::Unified | OpticalPass::Continue)
                    | Pass::Resolve(true)
                    | Pass::Compose(_)
                    | Pass::ComposeGuides(..)
            );
        types.gi_continuation_roulette &= matches!(pass, Pass::RestirGi | Pass::RestirGiCandidate);
        types.enclosed &=
            surfaces && !pass.restir_gi() && !matches!(pass, Pass::OrcaSharc(_) | Pass::NrcTrace);
        // A front-facing diffuse probe may enter glass on its second hit
        // even when its dispatch does not produce any rear guides.
        types.dispersive &= matches!(
            pass,
            Pass::Probe(_) | Pass::RearTransmission | Pass::Optics(..)
        );
        types.scattering &= matches!(
            pass,
            Pass::Optics(_, OpticalPass::Unified | OpticalPass::Continue)
        );
        // Direct replays the selected light. Only fresh draws need the pool.
        if !surfaces && types.proposals == Proposals::Pool {
            types.proposals = Proposals::Direct;
        }
        types.local_lighting = if pass == Pass::LocalSamples
            || self.local_lighting == LocalLighting::CompactEmitters
                && matches!(
                    pass,
                    Pass::Direct(_)
                        | Pass::Base {
                            indirect: true,
                            diffuse: true
                        }
                        | Pass::Probe(_)
                        | Pass::RearTransmission
                        | Pass::Optics(..)
                ) {
            LocalLighting::CompactEmitters
        } else {
            LocalLighting::Off
        };
        types.ray_generation = self.ray_generation
            && match pass {
                Pass::Probe(_) | Pass::Optics(..) => true,
                // Inline ray queries reduced the cost of the Vulkan NRC receiver
                // pass in the courtyard replay. Keep the existing DX12 selection.
                Pass::RearTransmission => !self.indirect_ray_generation,
                Pass::RestirGiCandidate | Pass::OrcaSharc(false) | Pass::NrcTrace => {
                    self.indirect_ray_generation
                }
                _ => false,
            };
        types.indirect_ray_generation = false;
        types.adaptive_glass &= pass == Pass::RearTransmission;
        types.front_probes = if self.ray_generation {
            match pass {
                Pass::Ambient(_, _, true) if self.front_probes.grouped() => FrontProbes::Grouped,
                Pass::Probe(false) => self.front_probes,
                _ => FrontProbes::Ungrouped,
            }
        } else {
            FrontProbes::Ungrouped
        };
        if !matches!(
            pass,
            Pass::Samples | Pass::LocalSamples | Pass::Reconstructed
        ) {
            types.storage = self.storage;
        }
        types.adaptive_screen_probes = self.adaptive_screen_probes
            && matches!(
                pass,
                Pass::Ambient(_, _, true) | Pass::Base { indirect: true, .. } | Pass::DiffuseSignal
            );
        types.surface = if surfaces {
            self.surface
        } else {
            Surface::General
        };
        types
    }

    fn define(self, header: &mut String) {
        if self.separate_transmission {
            header.push_str("#define HY_SEPARATE_TRANSMISSION 1\n");
        }
        if self.nrc_checkerboard {
            header.push_str("#define HY_NRC_CHECKERBOARD 1\n");
        }
        if self.nrc_signal {
            header.push_str("#define HY_NRC_GATHER 1\n");
        }
        if self.pixel_gi {
            header.push_str("#define HY_PIXEL_GI 1\n");
        }
        if self.front_probes.grouped() {
            header.push_str("#define HY_GROUPED_FRONT 1\n");
        }
        if self.adaptive_screen_probes {
            header.push_str("#define HY_SCREEN_PROBES 1\n");
        }
        if self.dispersive {
            header.push_str("#define HY_DISPERSION 1\n");
        }
        if self.enclosed {
            header.push_str("#define HY_ENCLOSED 1\n");
        }
        if self.scattering {
            header.push_str("#define HY_VOLUME 1\n");
        }
        if self.local_lighting == LocalLighting::CompactEmitters {
            let _ = writeln!(
                header,
                "#define HY_LOCAL_SAMPLES {}u",
                super::emitters::SAMPLES
            );
        }
        if self.proposals == Proposals::Pool {
            // The proposal carries a resolved cell. All the consumers handle
            // it before replaying a finite light, including history and tails.
            header.push_str("#define HY_SAMPLES 1\n#define TI_SKY_SUFFIX 1\n");
        }
        match self.storage {
            SurfaceLayout::Constant => header.push_str("#define HY_COMPACT 1\n"),
            SurfaceLayout::Tagged => header.push_str("#define HY_TAGGED 1\n"),
            SurfaceLayout::Full => {}
        }
        if self.basic_vertices {
            header.push_str("#define TI_BASIC_VERTEX 1\n#define TI_UNIFORM_POSE_STRIDE 1\n");
        }
        if self.surface == Surface::CoreRepeat {
            header.push_str(concat!(
                "#define FIXED_MATERIAL 1\n#define TI_SIMPLE_LOBES 1\n",
                "#define TI_CORE_MAPS 1\n#define TI_CORE_REPEAT 1\n#define TI_NO_SCATTERING 1\n",
            ));
        } else if self.surface != Surface::General {
            header.push_str("#define TI_POINT_COLOR 1\n");
            if self.surface == Surface::PointDielectric {
                header.push_str("#define TI_ATLAS_DIELECTRIC 1\n");
            }
        }
        if matches!(self.cutouts, Cutouts::Point | Cutouts::IndexedPoint) {
            header.push_str("#define TI_POINT_CUTOUTS 1\n");
        }
        if matches!(self.cutouts, Cutouts::Block | Cutouts::IndexedBlock) {
            header.push_str("#define TI_BLOCK_CUTOUTS 1\n");
        }
        if matches!(self.cutouts, Cutouts::IndexedPoint | Cutouts::IndexedBlock) {
            header.push_str("#define TI_INDEXED_CUTOUTS 1\n");
        }
        if self.directional {
            header.push_str("#define TI_DIRECTIONAL_ANALYTICS 1\n");
        }
        if self.proposals == Proposals::ConstantSky {
            header.push_str("#define TI_FLAT_SKY 1\n");
        }
    }
}

#[derive(Default)]
pub(super) struct Programs {
    pub types: LightingTypes,
    cached: HashMap<Pass, Program>,
}
struct Program {
    types: LightingTypes,
    scene: Layout,
    point: Option<pbr::PointPathShader>,
    size: [u32; 2],
    pipeline: ShaderPipeline,
}

macro_rules! shader {
    ($name:literal) => {
        include_str!(concat!("../../../../../shaders/hybrid/", $name, ".hlsli"))
    };
}

const LIGHTS: &str = concat!(
    include_str!("../../../../../shaders/sampling/scene/env_draw.hlsli"),
    include_str!("../../../../../shaders/sampling/scene/emitter_map.hlsli"),
    include_str!("../../../../../shaders/sampling/scene/light_segment.hlsli"),
    include_str!("../../../../../shaders/sampling/scene/nee_global.hlsli"),
    include_str!("../../../../../shaders/sampling/scene/nee_select.hlsli"),
    include_str!("../../../../../shaders/sampling/scene/light_candidate.hlsli")
);

impl Programs {
    pub fn get(
        &mut self,
        pass: Pass,
        size: [u32; 2],
        scene: Layout,
        point: Option<pbr::PointPathShader>,
    ) -> Result<&ShaderPipeline> {
        let types = self.types.for_pass(pass);
        if self.cached.get(&pass).is_none_or(|old| {
            !old.scene.supports(scene)
                || old.point != point
                || old.size != size
                || old.types != types
        }) {
            let pipeline = build(pass, size, scene, point, types)?;
            self.cached.insert(
                pass,
                Program {
                    types,
                    scene,
                    point,
                    size,
                    pipeline,
                },
            );
        }
        self.cached
            .get(&pass)
            .map(|p| &p.pipeline)
            .ok_or_else(|| invalid("missing hybrid program"))
    }
}

impl Pass {
    pub(super) const fn transmission_inputs(self, types: LightingTypes) -> &'static [&'static str] {
        if !types.separate_transmission {
            return &[];
        }
        match self {
            Self::Optics(..) | Self::Resolve(_) => &["hy_transmission_out"],
            Self::Compose(_) | Self::ComposeGuides(..) => &["hy_transmission"],
            _ => &[],
        }
    }

    pub(super) const fn resource_names(self, types: LightingTypes) -> &'static [&'static str] {
        match (types.pixel_gi, self) {
            (true, Self::DiffuseSignal) if types.nrc_signal => &[
                "gbuf",
                "sunlight",
                "ambient",
                "receivers",
                "bounce_ray",
                "nrc_distance",
                "virtual_depth",
                "hy_signal_out",
            ],
            (true, Self::DiffuseSignal) => &[
                "gbuf",
                "sunlight",
                "ambient",
                "receivers",
                "bounce_ray",
                "optical",
                "virtual_depth",
                "hy_signal_out",
            ],
            (true, Self::Base { indirect: true, .. }) => {
                &["gbuf", "sunlight", "ambient", "receivers", "bounce_ray"]
            }
            (_, Self::Resolve(true)) if types.direct_specular_plane != 0 => &[
                "gbuf",
                "optical",
                "records",
                "next_queue",
                "hy_signal_out",
                "receivers",
                "hy_motion_out",
                "hy_normal_out",
                "hy_depth_out",
                "sunlight",
            ],
            _ => self.inputs(),
        }
    }

    pub(super) fn split_probes(self, layout: Layout) -> bool {
        self == Self::Probe(true) && (layout.software || layout.opacity || layout.masks != 0)
    }

    // The rear half never deposits into the grid. Software traversal
    // already has the prior pose, but hardware still needs this input.
    pub(super) fn rear_inputs<T: Copy>(
        self,
        values: &[T],
        layout: Layout,
    ) -> impl Iterator<Item = T> {
        self.inputs()
            .iter()
            .zip(values.iter().copied())
            .filter_map(move |(&name, value)| {
                (name != "frame_grid" && (!layout.software || name != "prior_pose"))
                    .then_some(value)
            })
    }

    pub const fn inputs(self) -> &'static [&'static str] {
        match self {
            Self::Samples => &["emitters", "light_distribution", "sky"],
            Self::LocalSamples => &[],
            Self::GBuffer(false) => &["receivers", "previous_g", "previous_di", "feedback_out"],
            Self::GBuffer(true) => &[
                "receivers",
                "previous_g",
                "previous_di",
                "feedback_out",
                "hy_motion_out",
                "hy_normal_out",
                "hy_depth_out",
            ],
            Self::Direct(false) => &["receivers", "gbuf", "current_di"],
            Self::Direct(true) => &["receivers", "gbuf", "current_di", "hy_signal_out"],
            Self::Ambient(_, false, false) => &["receivers", "gbuf", "sunlight"],
            Self::Ambient(_, true, false) => &["receivers", "gbuf", "sunlight", "hy_signal_out"],
            Self::Ambient(_, false, true) => &[
                "receivers",
                "gbuf",
                "sunlight",
                "next_queue",
                "feedback_out",
            ],
            Self::Ambient(_, true, true) => &[
                "receivers",
                "gbuf",
                "sunlight",
                "next_queue",
                "feedback_out",
                "hy_signal_out",
            ],
            Self::Probe(true) => &[
                "receivers",
                "gbuf",
                "frame_grid",
                "next_queue",
                "feedback_out",
                "prior_pose",
                "hy_direct_rw",
                "hy_motion_out",
                "hy_normal_out",
                "hy_depth_out",
            ],
            Self::Probe(false) => &[
                "receivers",
                "gbuf",
                "frame_grid",
                "next_queue",
                "feedback_out",
            ],
            Self::RearTransmission => &[
                "receivers",
                "gbuf",
                "next_queue",
                "feedback_out",
                "prior_pose",
                "hy_direct_rw",
                "hy_motion_out",
                "hy_normal_out",
                "hy_depth_out",
            ],
            Self::ProbeFirst => &["receivers", "gbuf", "hy_front_queue"],
            Self::RestirGi | Self::RestirGiCandidate | Self::RestirGiResolve => &[
                "receivers",
                "gbuf",
                "previous_g",
                "gi_positions",
                "gi_records",
                "gi_options",
            ],
            Self::OrcaSharc(true) => &["receivers", "gbuf", "frame_grid", "gi_options"],
            Self::OrcaSharc(false) => &[
                "receivers",
                "gbuf",
                "frame_grid",
                "gi_options",
                "orca_seeds",
            ],
            Self::NrcTrace => &["receivers", "gbuf", "nrc_records", "gi_options"],
            Self::DiffuseSignal => &[
                "gbuf",
                "sunlight",
                "ambient",
                "receivers",
                "frame_grid",
                "bounce_ray",
                "optical",
                "virtual_depth",
                "hy_signal_out",
            ],
            Self::Merge => &["receivers", "gbuf", "frame_grid", "cache_read"],
            Self::Base { indirect: true, .. } => &[
                "gbuf",
                "sunlight",
                "ambient",
                "receivers",
                "frame_grid",
                "bounce_ray",
            ],
            Self::Base {
                indirect: false, ..
            } => &["gbuf", "sunlight", "ambient", "receivers"],
            Self::Optics(true, _) => &[
                "receivers",
                "gbuf",
                "base_hdr",
                "next_queue",
                "feedback_out",
                "bounce_ray",
            ],
            Self::Optics(false, _) => &[
                "receivers",
                "gbuf",
                "base_hdr",
                "next_queue",
                "feedback_out",
            ],
            Self::Resolve(false) => &["gbuf", "optical"],
            Self::Resolve(true) => &[
                "gbuf",
                "optical",
                "records",
                "next_queue",
                "hy_signal_out",
                "receivers",
                "hy_motion_out",
                "hy_normal_out",
                "hy_depth_out",
            ],
            Self::Compose(_) => &[
                "receivers",
                "gbuf",
                "sunlight",
                "ambient",
                "base_hdr",
                "optical",
                "resolved",
            ],
            Self::ComposeGuides(_, false) => &[
                "receivers",
                "gbuf",
                "base_hdr",
                "optical",
                "resolved",
                "hy_motion_out",
                "hy_depth_out",
                "hy_hdr_out",
            ],
            Self::ComposeGuides(_, true) => &[
                "receivers",
                "gbuf",
                "base_hdr",
                "optical",
                "resolved",
                "virtual_motion",
                "virtual_depth",
                "hy_motion_out",
                "hy_depth_out",
                "hy_hdr_out",
            ],
            Self::Temporal => &[
                "receivers",
                "gbuf",
                "linear_now",
                "previous_g",
                "previous_hdr",
            ],
            Self::Guides(false) => &[
                "receivers",
                "gbuf",
                "linear_now",
                "hy_motion_out",
                "hy_depth_out",
                "hy_hdr_out",
            ],
            Self::Guides(true) => &[
                "receivers",
                "gbuf",
                "linear_now",
                "virtual_motion",
                "virtual_depth",
                "hy_motion_out",
                "hy_depth_out",
                "hy_hdr_out",
            ],
            Self::Reconstructed => &["hy_upscaled"],
        }
    }
    const fn restir_gi(self) -> bool {
        matches!(
            self,
            Self::RestirGi | Self::RestirGiCandidate | Self::RestirGiResolve
        )
    }
    pub const fn lighting(self) -> bool {
        matches!(
            self,
            Self::LocalSamples
                | Self::GBuffer(_)
                | Self::Direct(_)
                | Self::RestirGi
                | Self::RestirGiCandidate
                | Self::RestirGiResolve
                | Self::OrcaSharc(_)
                | Self::NrcTrace
                | Self::Probe(_)
                | Self::RearTransmission
                | Self::Optics(..)
        )
    }
    pub const fn geometry(self) -> bool {
        !matches!(
            self,
            Self::Samples
                | Self::Temporal
                | Self::Guides(_)
                | Self::ComposeGuides(..)
                | Self::Reconstructed
                | Self::Ambient(..)
                | Self::Merge
                | Self::DiffuseSignal
                | Self::Base { .. }
                | Self::Resolve(_)
        )
    }
    const fn function(self) -> (&'static str, &'static str) {
        match self {
            Self::Samples => ("HY_PREPARE", "hy_samples"),
            Self::LocalSamples => ("HY_LOCAL_PREPARE", "hy_local_samples"),
            Self::GBuffer(_) => ("HY_GBUFFER", "hy_init"),
            Self::Direct(_) => ("HY_DIRECT", "hy_direct"),
            Self::Ambient(..) => ("HY_AMBIENT", "hy_ambient"),
            Self::ProbeFirst => ("HY_PROBE_FIRST", "hy_probe_first"),
            Self::Probe(_) | Self::RearTransmission => ("HY_PROBE", "hy_probe"),
            Self::DiffuseSignal => ("HY_COMBINED", "hy_diffuse_signal"),
            Self::Merge => ("HY_MERGE", "hy_merge_intervals"),
            Self::RestirGi => ("HY_GI_TRACE", "hy_restir_gi"),
            Self::RestirGiCandidate => ("HY_GI_TRACE", "hy_gi_trace_candidate"),
            Self::RestirGiResolve => ("HY_GI_TRACE", "hy_restir_gi"),
            Self::OrcaSharc(_) => ("HY_ORCA_SHARC", "hy_orca_sharc"),
            Self::NrcTrace => ("HY_NRC_TRACE", "hy_trace_nrc"),
            Self::Base { .. } => ("HY_BASE", "hy_base"),
            Self::Optics(..) => ("HY_OPTICS", "hy_optics"),
            Self::Resolve(_) => ("HY_RESOLVE", "hy_resolve"),
            Self::Compose(_) | Self::ComposeGuides(..) => ("HY_COMPOSE", "hy_compose"),
            Self::Temporal => ("HY_TEMPORAL", "hy_temporal"),
            Self::Guides(_) => ("HY_GUIDES", "hy_guides"),
            Self::Reconstructed => ("HY_RECONSTRUCTED", "hy_reconstructed"),
        }
    }
}

fn build(
    pass: Pass,
    size: [u32; 2],
    layout: Layout,
    point: Option<pbr::PointPathShader>,
    types: LightingTypes,
) -> Result<ShaderPipeline> {
    let mut inputs = vec!["raw_data"];
    let layout = if pass.geometry() {
        layout
    } else {
        Layout::default()
    };
    let point = point.filter(|_| pass.geometry());
    if pass.split_probes(layout) {
        inputs.extend(pass.rear_inputs(pass.inputs(), layout));
    } else {
        inputs.extend_from_slice(pass.resource_names(types));
    }
    if types.enclosed && matches!(pass, Pass::GBuffer(_)) {
        inputs.push("next_queue");
    }
    inputs.extend_from_slice(pass.transmission_inputs(types));
    if types.front_probes.grouped() && pass != Pass::ProbeFirst {
        inputs.push("hy_front_queue");
    }
    if types.local_lighting == LocalLighting::CompactEmitters && matches!(pass, Pass::Direct(_)) {
        inputs.push("hy_strata");
    }
    let filtered = matches!(
        pass,
        Pass::Ambient(true, ..)
            | Pass::Base { diffuse: true, .. }
            | Pass::Compose(true)
            | Pass::ComposeGuides(true, _)
            | Pass::Optics(true, _)
    );
    if filtered {
        inputs.push("hy_filtered");
    }
    if pass.lighting() {
        inputs.extend(["emitters", "light_distribution", "sky"]);
    }
    if types.proposals == Proposals::Pool {
        inputs.push("hy_proposals");
    }
    if pass.geometry() {
        layout.append_inputs(&mut inputs, true);
    }
    let (selector, entry) = pass.function();
    let mut header = format!(
        "#define {selector} 1\n#define TI_INTEGRATE 1\n#define TI_PREFIX 4\n\
         #define TI_NO_MAPS {}\n#define HY_TABLE_START {}u\n#define HY_POOL_SIDE {POOL_SIDE}u\n",
        u32::from(layout.pages == 0),
        super::filters::TABLE_START
    );
    types.define(&mut header);
    if types.direct_specular_plane != 0 {
        let _ = writeln!(
            header,
            "#define HY_DIRECT_SPECULAR_PLANE {}u",
            types.direct_specular_plane
        );
    }
    if matches!(pass, Pass::ProbeFirst | Pass::Probe(false))
        && types.front_probes == FrontProbes::SplitFirstHit
    {
        let _ = writeln!(
            header,
            "#define HY_FRONT_HIT_BYTES {}u",
            super::probes::FRONT_HIT_BYTES
        );
    }
    if pass == Pass::Probe(false) && types.front_probes == FrontProbes::SplitFirstHit {
        header.push_str("#define HY_PROBE_FIRST_REPLAY 1\n");
    }
    match pass {
        Pass::Guides(true) => header.push_str("#define HY_VIRTUAL_GUIDES 1\n"),
        Pass::ComposeGuides(_, virtual_image) => {
            header.push_str("#define HY_COMPOSE_GUIDES 1\n#define HY_GUIDES 1\n");
            if virtual_image {
                header.push_str("#define HY_VIRTUAL_GUIDES 1\n");
            }
        }
        Pass::Optics(_, OpticalPass::Reflect) => header.push_str("#define HY_REFLECT_FIRST 1\n"),
        Pass::Optics(_, OpticalPass::Continue) => header.push_str("#define HY_CONTINUE 1\n"),
        _ => {}
    }
    if matches!(pass, Pass::GBuffer(_)) {
        header.push_str("#define HY_INIT 1\n");
    }
    if filtered {
        header.push_str("#define HY_FILTERED 1\n");
    }
    if pass == Pass::Probe(true) {
        header.push_str("#define HY_SHEET_GUIDES 1\n");
        if types.separate_transmission {
            header.push_str("#define HY_TRANSMISSION_REAR 1\n");
        }
        if pass.split_probes(layout) {
            header.push_str("#define HY_REAR_ONLY 1\n");
        }
    }
    if pass == Pass::RearTransmission {
        if types.adaptive_glass {
            header.push_str("#define HY_ADAPTIVE_GLASS 1\n");
        }
        header.push_str(
            "#define HY_SHEET_GUIDES 1\n#define HY_REAR_ONLY 1\n#define HY_TRANSMISSION_REAR 1\n",
        );
    }
    if pass.geometry() {
        // Diffuse GI rays need only distance before decoding the hit material.
        // Optical rays can project the hit into the screen before shading.
        let material_hits = matches!(
            pass,
            Pass::ProbeFirst
                | Pass::Probe(_)
                | Pass::RearTransmission
                | Pass::OrcaSharc(_)
                | Pass::NrcTrace
        ) || pass.restir_gi();
        if material_hits && !layout.software {
            header.push_str("#define TI_RESOLVE_AT_MATERIAL 1\n");
        }
        header.push_str(QUERY);
    } else {
        header.push_str("\n// TI_SCENE_FUNCTIONS\n");
    }
    if let Some(p) = point {
        header.push_str(concat!(
            "\n#define TI_POINT_PROGRAM 1\n#define TI_POINT_PARAM(i) asfloat(TI_RAW(25u+(i)))\n",
            "#define TI_POINT_COUNT (TI_RAW(33u).x)\n",
            "#define TI_POINT_ROW(i) TI_RAW(HY_TABLE_START+(i))\n",
            "#define TI_POINT_WORD(i) TI_RAW_WORD(HY_TABLE_START,(i))\n",
        ));
        if layout.pages > 1 {
            header.push_str("#define TI_POINT_LOOKUP 1\n");
        }
        if let Some(source) = p.emission {
            header.push_str("#define TI_POINT_EMISSION 1\n");
            header.push_str(source);
            header.push('\n');
        }
        header.push_str(p.path);
        header.push('\n');
    }
    if pass.geometry() {
        header.push_str(material::PATH_SURFACE);
    }
    // The direct reservoir and optical stages use the same dielectric
    // interface law. Only the latter need the extra transport routines.
    header.push_str(concat!(
        "\n#define TI_OPTICAL_INTERFACE_ONLY 1\n",
        include_str!("../../../../../shaders/sampling/scene/bsdf.hlsli"),
    ));
    header.push_str(shader!("common"));
    if types.local_lighting == LocalLighting::CompactEmitters {
        header.push_str(shader!("emitters"));
    }
    if pass == Pass::Samples {
        header.push_str(light_distribution::ADDRESS);
        header.push_str(concat!(
            include_str!("../../../../../shaders/sampling/scene/env_draw.hlsli"),
            include_str!("../../../../../shaders/sampling/scene/nee_global.hlsli"),
        ));
        header.push_str(shader!("samples"));
    }
    if matches!(
        pass,
        Pass::Direct(true) | Pass::Ambient(_, true, _) | Pass::DiffuseSignal
    ) {
        header.push_str("#define HY_PACK_SIGNAL 1\n");
        header.push_str(shader!("denoise"));
    }
    if pass == Pass::Resolve(true) {
        header.push_str("#define HY_PACK_SIGNAL 1\n");
    }
    if matches!(
        pass,
        Pass::GBuffer(true) | Pass::Probe(true) | Pass::RearTransmission | Pass::Resolve(true)
    ) {
        header.push_str("#define HY_NRD_GUIDES 1\n");
        header.push_str(shader!("denoise"));
    }
    if matches!(pass, Pass::Probe(true) | Pass::RearTransmission) && !layout.software {
        header.push_str(include_str!(
            "../../../../../shaders/sampling/scene/motion.hlsli"
        ));
    }
    if matches!(pass, Pass::Optics(..) | Pass::RearTransmission)
        || (pass == Pass::Probe(true) && types.separate_transmission)
        || types.enclosed
    {
        if matches!(pass, Pass::Optics(_, OpticalPass::Continue))
            && types.enclosed
            && !types.dispersive
            && !layout.software
            && point.is_none()
        {
            // Fixed IORs are recoverable from the original instance's palette
            // row. This keeps only the active IOR live across ray queries.
            header.push_str("#define HY_COMPACT_MEDIA 1\n");
        }
        header.push_str(concat!(
            include_str!("../../../../../shaders/sampling/scene/media.hlsli"),
            include_str!("../../../../../shaders/sampling/scene/medium_transport.hlsli"),
        ));
        if types.enclosed {
            header.push_str(shader!("sensor"));
        }
    }
    if pass.geometry() && pass != Pass::ProbeFirst {
        header.push_str(shader!("surface"));
    }
    if pass.lighting() {
        header.push_str(light_distribution::ADDRESS);
        header.push_str(LIGHTS);
        header.push_str(shader!("samples"));
        if matches!(pass, Pass::Probe(_) | Pass::RearTransmission)
            || (matches!(pass, Pass::Optics(..))
                && types.proposals == Proposals::Pool
                && types.local_lighting == LocalLighting::CompactEmitters)
        {
            header.push_str(shader!("optical_lights"));
        }
        header.push_str(shader!("lighting"));
        header.push_str(shader!("reservoir"));
    }
    if pass == Pass::LocalSamples {
        header.push_str(shader!("strata"));
    }
    if matches!(
        pass,
        Pass::Base { indirect: true, .. } | Pass::DiffuseSignal
    ) {
        header.push_str("#define HY_GATHER 1\n");
    }
    if matches!(
        pass,
        Pass::Ambient(_, _, true)
            | Pass::ProbeFirst
            | Pass::Probe(_)
            | Pass::RearTransmission
            | Pass::Merge
            | Pass::Base { indirect: true, .. }
            | Pass::DiffuseSignal
            | Pass::Optics(..)
    ) {
        header.push_str(shader!("work"));
    }
    if matches!(
        pass,
        Pass::ProbeFirst
            | Pass::Probe(_)
            | Pass::RearTransmission
            | Pass::RestirGi
            | Pass::RestirGiCandidate
            | Pass::RestirGiResolve
            | Pass::OrcaSharc(_)
            | Pass::NrcTrace
            | Pass::Optics(..)
    ) {
        header.push_str(shader!("secondary_ray"));
    }
    if matches!(pass, Pass::ProbeFirst | Pass::Probe(_)) {
        header.push_str(shader!("front_probe"));
    }
    if matches!(
        pass,
        Pass::Ambient(_, _, true) | Pass::Probe(_) | Pass::Optics(..) | Pass::Resolve(true)
    ) {
        header.push_str(shader!("irradiance"));
    }
    if matches!(
        pass,
        Pass::Probe(_) | Pass::RearTransmission | Pass::Optics(..)
    ) {
        header.push_str(shader!("proposal"));
        if types.enclosed {
            header.push_str(shader!("embedded"));
        }
    }
    if matches!(
        pass,
        Pass::Probe(_)
            | Pass::RearTransmission
            | Pass::Merge
            | Pass::Base { indirect: true, .. }
            | Pass::DiffuseSignal
    ) {
        if types.pixel_gi {
            header.push_str(shader!("restir_gi_resolve"));
        } else {
            header.push_str(shader!("cascades"));
        }
    }
    if pass.restir_gi() {
        if pass == Pass::RestirGiResolve {
            header.push_str("#define HY_GI_CANDIDATE_BUFFER 1\n");
        }
        if pass == Pass::RestirGiCandidate {
            header.push_str("#define HY_GI_ONLY_CANDIDATE 1\n");
        }
        if types.gi_continuation_roulette {
            header.push_str("#define HY_GI_CONTINUATION_ROULETTE 1\n");
        }
        header.push_str(shader!("restir_gi"));
    }
    if pass == Pass::NrcTrace {
        header.push_str(include_str!(
            "../../../../../shaders/sampling/scene/nrc_record.hlsli"
        ));
        header.push_str(shader!("nrc"));
    }
    if let Pass::OrcaSharc(seed) = pass {
        let _ = writeln!(
            header,
            "#define TI_ORCA 1\n#define TI_ORCA_LEVELS 2u\n#define TI_FRAME_SEED {}",
            u32::from(seed)
        );
        let (begin, end) = shader!("orca_sharc")
            .split_once("/* TI_FRAME_CACHE_SHARED */")
            .ok_or_else(|| invalid("missing combined cache shader splice"))?;
        header.push_str(begin);
        header.push_str(concat!(
            include_str!("../../../../../shaders/sampling/scene/frame_cache.hlsli"),
            include_str!("../../../../../shaders/sampling/scene/sharc_grid.hlsli"),
            include_str!("../../../../../shaders/sampling/scene/sharc.hlsli")
        ));
        header.push_str(end);
    }
    if matches!(
        pass,
        Pass::Base { .. } | Pass::DiffuseSignal | Pass::Resolve(_)
    ) {
        header.push_str(shader!("resolve"));
    }
    if matches!(pass, Pass::Optics(..)) {
        if types.scattering {
            header.push_str(shader!("volume"));
        }
        header.push_str(shader!("optics"));
    }
    if matches!(pass, Pass::ComposeGuides(..)) {
        header.push_str(shader!("guides"));
    }
    if matches!(pass, Pass::Compose(_) | Pass::ComposeGuides(..)) {
        header.push_str(shader!("compose"));
    }
    if let Pass::Ambient(_, _, secondary) = pass {
        if !secondary {
            header.push_str("#define HY_NO_SECONDARY 1\n");
        }
        header.push_str(shader!("occlusion"));
    }
    if pass == Pass::Temporal {
        header.push_str(shader!("temporal"));
    }
    if matches!(pass, Pass::Guides(_) | Pass::Reconstructed) {
        header.push_str(shader!("guides"));
    }
    let bounds = if types.nrc_checkerboard {
        "uint2((HY_SIZE.x+1u)/2u,HY_SIZE.y)"
    } else if pass == Pass::OrcaSharc(true) {
        "gi_options.Load2(20u)"
    } else if pass == Pass::LocalSamples {
        // All lanes of the last group participate in the area reduction.
        "uint2(8u,8u*hy_local_count())"
    } else if pass == Pass::Samples {
        "HY_POOL_SIDE"
    } else if matches!(pass, Pass::Temporal | Pass::Reconstructed) {
        "TI_RAW(24u).yz"
    } else {
        "settings.region.xy"
    };
    let launch =
        if pass == Pass::ProbeFirst || types.ray_generation && pass == Pass::RestirGiCandidate {
            Launch::RayBufferUpdate
        } else if types.ray_generation {
            Launch::RayGeneration
        } else if matches!(
            pass,
            Pass::Merge
                | Pass::DiffuseSignal
                | Pass::Guides(_)
                | Pass::ComposeGuides(..)
                | Pass::RestirGiCandidate
        ) {
            Launch::BufferUpdate
        } else {
            "".into()
        };
    let mut prelude = resident::prelude(&header);
    if pass.restir_gi() {
        prelude.insert_str(
            0,
            concat!(
                "#define TILEINK_EXTERNAL_RTXDI_GI 1\n",
                "#include \"Rtxdi/GI/ReSTIRGIParameters.h\"\n"
            ),
        );
    }
    let mut pipeline = lighting_kernel(
        size,
        &inputs,
        &prelude,
        launch,
        &format!("if(all(p<{bounds})){entry}(p);}}"),
        layout,
    )?;
    if types.ray_generation {
        use crate::native::runtime::program_shader::KernelExecution;
        for step in std::rc::Rc::make_mut(&mut pipeline.passes) {
            if let crate::shared::shader::ShaderKernelCode::Source { execution, .. } =
                &mut step.kernel.code
            {
                *execution = KernelExecution::RayGeneration;
            }
        }
    }
    Ok(pipeline)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::runtime::program_shader::{dxc, pipeline};

    #[test]
    fn hybrid_restir_roulette_specializes_only_candidate_producers() {
        let previous = super::super::Settings {
            restir_gi: Some(super::super::RestirGi::default()),
            ..Default::default()
        };
        let mut current = previous;
        let roulette = &mut current.restir_gi.as_mut().unwrap().continuation_roulette;
        assert!(!*roulette);
        *roulette = true;
        assert!(!current.shares_history(&previous));

        let lighting = LightingTypes {
            gi_continuation_roulette: true,
            ..Default::default()
        };
        for (pass, expected) in [
            (Pass::RestirGi, true),
            (Pass::RestirGiCandidate, true),
            (Pass::RestirGiResolve, false),
            (Pass::OrcaSharc(false), false),
            (Pass::NrcTrace, false),
        ] {
            assert_eq!(lighting.for_pass(pass).gi_continuation_roulette, expected);
        }
    }

    #[test]
    fn hybrid_optical_media_compiles_with_fixed_and_dispersive_ior() {
        for (dispersive, software, compact) in [
            (false, false, true),
            (true, false, false),
            (false, true, false),
        ] {
            let stage = Pass::Optics(
                true,
                if software {
                    OpticalPass::Unified
                } else {
                    OpticalPass::Continue
                },
            );
            let types = LightingTypes {
                enclosed: true,
                dispersive,
                scattering: true,
                ..Default::default()
            }
            .for_pass(stage);
            let layout = Layout {
                meshes: 2,
                software,
                ..Layout::default()
            };
            let kernel = build(stage, [24, 16], layout, None, types).unwrap_or_else(|error| {
                panic!("dispersive={dispersive}, software={software}: {error}")
            });
            check(&kernel, stage.function().1);
            let crate::shared::shader::ShaderKernelCode::Source { native, .. } =
                &kernel.passes()[0].kernel.code
            else {
                unreachable!();
            };
            assert_eq!(
                native
                    .get()
                    .unwrap()
                    .text(false)
                    .unwrap()
                    .contains("#define HY_COMPACT_MEDIA 1"),
                compact,
            );
        }
    }

    #[test]
    fn hybrid_compose_guides_compile_for_virtual_and_camera_inputs() {
        for storage in [SurfaceLayout::Full, SurfaceLayout::Tagged] {
            for filtered in [false, true] {
                for virtual_image in [false, true] {
                    let pass = Pass::ComposeGuides(filtered, virtual_image);
                    let types = LightingTypes {
                        storage,
                        ..Default::default()
                    }
                    .for_pass(pass);
                    let kernel = build(pass, [17, 13], Layout::default(), None, types).unwrap();
                    check(&kernel, pass.function().1);
                }
            }
        }
    }
    #[test]
    fn hybrid_transmission_receiver_compiles_for_open_and_closed_interfaces() {
        let layout = Layout {
            meshes: 2,
            ..Layout::default()
        };
        for pass in [Pass::RearTransmission, Pass::Probe(true)] {
            for enclosed in [false, true] {
                let types = LightingTypes {
                    enclosed,
                    separate_transmission: true,
                    ..Default::default()
                }
                .for_pass(pass);
                let kernel = build(pass, [24, 16], layout, None, types).unwrap();
                check(&kernel, pass.function().1);
            }
        }
    }

    #[test]
    fn hybrid_separate_transmission_passes_compile() {
        let layout = Layout {
            meshes: 2,
            ..Layout::default()
        };
        for pass in [
            Pass::Optics(true, OpticalPass::Reflect),
            Pass::Optics(true, OpticalPass::Continue),
            Pass::Resolve(true),
            Pass::ComposeGuides(true, false),
        ] {
            let types = LightingTypes {
                enclosed: true,
                separate_transmission: true,
                ..Default::default()
            }
            .for_pass(pass);
            let kernel = build(pass, [24, 16], layout, None, types)
                .unwrap_or_else(|error| panic!("{pass:?}: {error}"));
            check(&kernel, pass.function().1);
        }
    }

    #[test]
    fn hybrid_nrc_consumers_bind_distance_only_for_diffuse_packing() {
        let types = LightingTypes {
            pixel_gi: true,
            nrc_signal: true,
            ..Default::default()
        };
        for pass in [
            Pass::DiffuseSignal,
            Pass::Base {
                diffuse: true,
                indirect: true,
            },
            Pass::Base {
                diffuse: false,
                indirect: true,
            },
        ] {
            let scoped = types.for_pass(pass);
            assert!(scoped.nrc_signal);
            assert_eq!(
                pass.resource_names(scoped).contains(&"nrc_distance"),
                pass == Pass::DiffuseSignal
            );
            let kernel = build(pass, [17, 13], Layout::default(), None, scoped).unwrap();
            check(&kernel, pass.function().1);
        }
        let restir = LightingTypes {
            nrc_signal: false,
            ..types
        }
        .for_pass(Pass::DiffuseSignal);
        assert!(
            Pass::DiffuseSignal
                .resource_names(restir)
                .contains(&"optical")
        );
    }

    #[test]
    fn hybrid_nrc_checkerboard_limits_specialization_to_trace_and_pack() {
        let full = LightingTypes {
            pixel_gi: true,
            nrc_signal: true,
            ..Default::default()
        };
        let half = LightingTypes {
            nrc_checkerboard: true,
            ..full
        };
        let scene = Layout {
            meshes: 2,
            ..Default::default()
        };
        for pass in [Pass::NrcTrace, Pass::DiffuseSignal, Pass::Compose(true)] {
            let types = half.for_pass(pass);
            if matches!(pass, Pass::NrcTrace | Pass::DiffuseSignal) {
                assert!(types.nrc_checkerboard);
                let kernel = build(pass, [9, 13], scene, None, types).unwrap();
                check(&kernel, pass.function().1);
            } else {
                assert!(types == full.for_pass(pass));
            }
        }
    }

    #[test]
    fn hybrid_indirect_ray_launch_requires_capable_backend() {
        let vulkan = LightingTypes {
            ray_generation: true,
            indirect_ray_generation: true,
            ..LightingTypes::default()
        };
        let fallback = [
            LightingTypes {
                ray_generation: false,
                ..vulkan
            },
            LightingTypes {
                indirect_ray_generation: false,
                ..vulkan
            },
        ];
        for pass in [
            Pass::RestirGiCandidate,
            Pass::OrcaSharc(false),
            Pass::NrcTrace,
        ] {
            assert!(vulkan.for_pass(pass).ray_generation);
            assert!(
                fallback
                    .iter()
                    .all(|frame| !frame.for_pass(pass).ray_generation)
            );
        }
        for pass in [Pass::RestirGi, Pass::RestirGiResolve, Pass::OrcaSharc(true)] {
            assert!(!vulkan.for_pass(pass).ray_generation);
        }
        assert!(!vulkan.for_pass(Pass::RearTransmission).ray_generation);
        assert!(!fallback[0].for_pass(Pass::RearTransmission).ray_generation);
        assert!(fallback[1].for_pass(Pass::RearTransmission).ray_generation);
    }

    #[test]
    fn hybrid_proposals_follow_the_pass_and_execution_mode() {
        let pooled = LightingTypes {
            proposals: Proposals::Pool,
            ray_generation: true,
            front_probes: FrontProbes::SplitFirstHit,
            ..LightingTypes::default()
        };
        for pass in [
            Pass::GBuffer(true),
            Pass::Probe(false),
            Pass::Optics(false, OpticalPass::Continue),
        ] {
            let types = pooled.for_pass(pass);
            assert!(types.proposals == Proposals::Pool);
            assert_eq!(types.ray_generation, !matches!(pass, Pass::GBuffer(_)));
            assert_eq!(types.front_probes.grouped(), pass == Pass::Probe(false));
            let compute = LightingTypes {
                ray_generation: false,
                ..pooled
            }
            .for_pass(pass);
            assert!(!compute.ray_generation);
            assert!(!compute.front_probes.grouped());
            assert!(compute.proposals == Proposals::Pool);
        }
        for pass in [Pass::Samples, Pass::Direct(true), Pass::Merge] {
            let types = pooled.for_pass(pass);
            assert!(types.proposals == Proposals::Direct);
            assert!(!types.ray_generation);
            assert!(!types.front_probes.grouped());
        }
        assert_eq!(
            pooled
                .for_pass(Pass::Ambient(true, false, true))
                .front_probes,
            FrontProbes::Grouped
        );
        assert!(
            !pooled
                .for_pass(Pass::Ambient(true, false, false))
                .front_probes
                .grouped()
        );
        assert!(!pooled.for_pass(Pass::Probe(true)).front_probes.grouped());
        let first = pooled.for_pass(Pass::ProbeFirst);
        assert_eq!(first.front_probes, FrontProbes::SplitFirstHit);
        assert!(first.ray_generation);
        assert!(first.proposals == Proposals::Direct);
        let flat = LightingTypes {
            proposals: Proposals::ConstantSky,
            ..LightingTypes::default()
        };
        assert!(flat.for_pass(Pass::Direct(false)).proposals == Proposals::ConstantSky);
        assert!(flat.for_pass(Pass::Merge).proposals == Proposals::Direct);
    }

    #[test]
    fn hybrid_volume_compiles_for_global_and_pooled_selection() {
        for software in [true, false] {
            let layout = Layout {
                meshes: 2,
                software,
                ..Layout::default()
            };
            let mut types = LightingTypes {
                scattering: true,
                enclosed: true,
                ray_generation: !software,
                ..Default::default()
            };
            if !software {
                types.proposals = Proposals::Pool;
            }
            assert!(!types.for_pass(Pass::Probe(true)).scattering);
            assert!(types.for_pass(Pass::Probe(true)).enclosed);
            assert!(types.for_pass(Pass::Probe(false)).enclosed);
            assert!(types.for_pass(Pass::GBuffer(false)).enclosed);
            assert!(
                types
                    .for_pass(Pass::Optics(true, OpticalPass::Reflect))
                    .enclosed
            );
            assert!(
                !types
                    .for_pass(Pass::Optics(true, OpticalPass::Reflect))
                    .scattering
            );
            let stage = Pass::Optics(
                true,
                if software {
                    OpticalPass::Unified
                } else {
                    OpticalPass::Continue
                },
            );
            let variant = types.for_pass(stage);
            assert!(variant.scattering);
            assert!(variant.enclosed);
            let kernel = build(stage, [24, 16], layout, None, variant).unwrap();
            check(&kernel, stage.function().1);
        }
    }

    #[test]
    fn hybrid_pooled_mirror_fits_full_texture_tables() {
        let stage = Pass::Probe(true);
        for software in [false, true] {
            let layout = Layout {
                meshes: 2,
                software,
                opacity: true,
                masks: 1,
                pages: 13,
                ..Layout::default()
            };
            let types = LightingTypes {
                proposals: Proposals::Pool,
                ray_generation: !software,
                ..LightingTypes::default()
            }
            .for_pass(stage);
            let kernel = build(stage, [24, 16], layout, None, types).unwrap();
            check(&kernel, stage.function().1);
        }
    }

    #[test]
    fn hybrid_native_stages_compile_without_a_gpu() {
        for scene in [
            Layout {
                meshes: 4,
                ..Layout::default()
            },
            Layout {
                meshes: 1,
                software: true,
                ..Layout::default()
            },
            Layout {
                meshes: 1,
                software: true,
                pages: 1,
                masks: 1,
                opacity: true,
                transport_masks: true,
                ..Layout::default()
            },
            Layout {
                meshes: 8,
                pages: 1,
                masks: 1,
                opacity: true,
                transport_masks: true,
                ..Layout::default()
            },
        ] {
            let mut camera = super::super::super::QueryKernel::new(
                super::super::super::QueryKind::Primary(super::super::super::PrimaryLayout::Full),
            );
            for raster in [false, true] {
                let kernel = camera.with_layout(scene, [17, 13], raster).unwrap();
                check(kernel, if raster { "raster" } else { "camera" });
            }
            if !scene.software && scene.opacity {
                let types = LightingTypes {
                    proposals: Proposals::Pool,
                    surface: Surface::CoreRepeat,
                    cutouts: Cutouts::IndexedBlock,
                    basic_vertices: true,
                    ray_generation: true,
                    ..Default::default()
                };
                // Only the independent queue consumers can run in RayGen.
                assert!(!types.for_pass(Pass::GBuffer(true)).ray_generation);
                for stage in [
                    Pass::Probe(false),
                    Pass::Probe(true),
                    Pass::Optics(true, OpticalPass::Reflect),
                    Pass::Optics(true, OpticalPass::Continue),
                ] {
                    let variant = types.for_pass(stage);
                    assert!(variant.ray_generation);
                    let kernel = build(stage, [24, 16], scene, None, variant).unwrap();
                    check(&kernel, stage.function().1);
                }
                let stage = Pass::GBuffer(true);
                let kernel = build(stage, [256, 256], scene, None, types.for_pass(stage)).unwrap();
                check(&kernel, "initial samples");
                let stage = Pass::Samples;
                let kernel = build(stage, [256, 256], scene, None, types.for_pass(stage)).unwrap();
                check(&kernel, "prepare samples");
            }
            for stage in [
                Pass::GBuffer(false),
                Pass::GBuffer(true),
                Pass::Direct(false),
                Pass::Direct(true),
                Pass::Ambient(false, false, true),
                Pass::Ambient(false, false, false),
                Pass::Ambient(true, false, true),
                Pass::Ambient(true, false, false),
                Pass::Ambient(false, true, true),
                Pass::Ambient(false, true, false),
                Pass::Ambient(true, true, true),
                Pass::Ambient(true, true, false),
                Pass::Probe(false),
                Pass::Probe(true),
                Pass::Merge,
                Pass::DiffuseSignal,
                Pass::Base {
                    diffuse: true,
                    indirect: true,
                },
                Pass::Base {
                    diffuse: true,
                    indirect: false,
                },
                Pass::Base {
                    diffuse: false,
                    indirect: true,
                },
                Pass::Base {
                    diffuse: false,
                    indirect: false,
                },
                Pass::Optics(false, OpticalPass::Unified),
                Pass::Optics(true, OpticalPass::Unified),
                Pass::Resolve(false),
                Pass::Resolve(true),
                Pass::Compose(false),
                Pass::Compose(true),
                Pass::Temporal,
                Pass::Guides(false),
                Pass::Guides(true),
                Pass::Reconstructed,
            ] {
                let kernel = build(stage, [17, 13], scene, None, LightingTypes::default()).unwrap();
                check(&kernel, stage.function().1);
            }
        }
    }

    #[test]
    fn hybrid_grouped_front_probe_stages_compile() {
        let scene = Layout {
            meshes: 8,
            pages: 13,
            masks: 1,
            opacity: true,
            transport_masks: true,
            ..Layout::default()
        };
        let types = LightingTypes {
            proposals: Proposals::Pool,
            ray_generation: true,
            front_probes: FrontProbes::SplitFirstHit,
            ..LightingTypes::default()
        };
        for stage in [
            Pass::Ambient(true, false, true),
            Pass::ProbeFirst,
            Pass::Probe(false),
        ] {
            let kernel = build(stage, [24, 16], scene, None, types.for_pass(stage)).unwrap();
            check(&kernel, stage.function().1);
        }
        let grouped = LightingTypes {
            front_probes: FrontProbes::Grouped,
            ..types
        };
        let stage = Pass::Probe(false);
        let kernel = build(stage, [24, 16], scene, None, grouped.for_pass(stage)).unwrap();
        check(&kernel, stage.function().1);
    }

    fn check(kernel: &ShaderPipeline, stage: &str) {
        let mut batch = crate::native::runtime::compute::ComputeBatch::new();
        pipeline::prewarm(&mut batch, kernel, false);
        let crate::shared::shader::ShaderKernelCode::Source { native, .. } =
            &kernel.passes()[0].kernel.code
        else {
            unreachable!()
        };
        let source = native.get().unwrap();
        for target in ["dxil", "spirv"] {
            dxc::compile_batch(&[source], target)
                .unwrap_or_else(|e| panic!("{stage:?} on {target}: {e}"));
        }
    }
}
