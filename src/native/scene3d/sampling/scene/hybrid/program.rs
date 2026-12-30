//! Each shader declares its data dependencies once. No algorithm-specific bindings
//! are added to Path. Grid passes access the current frame's scratch space only.
use super::super::{Layout, QUERY, light_distribution, material};
use super::{Result, pbr};
use crate::ShaderPipeline;
use crate::scene3d::sampling::{
    program::{Launch, lighting_kernel},
    resident,
};
use std::collections::HashMap;
use std::fmt::Write as _;

pub(super) const CAUSTIC_GUIDE_SIDE: u32 = 32;
pub(super) const OPTICAL_LIGHT_BUCKETS: u32 = 32_768;
pub(super) const OPTICAL_LIGHT_SLOTS: u32 = 8;
pub(super) const OPTICAL_LIGHT_EXTENT: [u32; 2] = [512, 512];

#[derive(Clone, Copy, Hash, PartialEq, Eq, Debug)]
pub(super) enum OpticalPass {
    Unified,
    Reflect,
    Continue,
}

#[derive(Clone, Copy, Hash, PartialEq, Eq, Debug)]
pub(super) enum Pass {
    Samples,
    GBuffer(bool),
    Direct(bool),
    ShadowSignal,
    Ambient(bool, bool),
    DiffuseSignal,
    Clear,
    Seed,
    Ascend,
    Descend,
    Probe(bool),
    Deposit,
    Merge,
    Convolve(bool),
    Lookup,
    CausticClear,
    CausticPilot,
    CausticPrefix,
    CausticTrace,
    OpticalLightClear,
    OpticalLightTrace,
    Base {
        diffuse: bool,
        indirect: bool,
        caustic: bool,
    },
    Optics(bool, OpticalPass, bool, bool),
    Resolve(bool, bool, bool, bool),
    Compose(bool, bool, bool),
    Temporal,
    Guides(bool, bool),
    Reconstructed(bool, bool),
}

#[derive(Clone, Copy, Default, Hash, PartialEq, Eq)]
pub(super) enum Proposals {
    #[default]
    Direct,
    Pool,
    ConstantSky,
}
#[derive(Clone, Copy, Default, Hash, PartialEq, Eq)]
pub(super) enum Surface {
    #[default]
    General,
    CoreRepeat,
}
#[derive(Clone, Copy, Default, Hash, PartialEq, Eq)]
pub(super) enum Cutouts {
    #[default]
    General,
    IndexedBlock,
}
#[derive(Clone, Copy, Default, Hash, PartialEq, Eq, Debug)]
pub(super) enum SurfaceLayout {
    #[default]
    Full,
    Tagged,
    Constant,
}
#[derive(Clone, Copy, Default, Hash, PartialEq, Eq)]
pub(super) struct LightingTypes {
    pub proposals: Proposals,
    pub surface: Surface,
    pub cutouts: Cutouts,
    pub ray_generation: bool,
    pub basic_vertices: bool,
    pub scattering: bool,
    pub enclosed: bool,
    pub sheets: bool,
    pub dispersion: bool,
    pub caustic: bool,
    pub mirrors: bool,
    pub optical_light_density: bool,
    pub daylight: bool,
    pub format: SurfaceLayout,
}
impl LightingTypes {
    pub fn for_pass(mut self, pass: Pass) -> Self {
        use Pass::*;
        if !pass.scene() {
            return Self {
                format: self.format,
                dispersion: self.dispersion
                    && matches!(pass, Resolve(true, true, ..) | Compose(true, true, _)),
                ..Self::default()
            };
        }
        self.ray_generation &= matches!(pass, Probe(_) | Optics(..));
        self.optical_light_density &= matches!(
            pass,
            Optics(_, OpticalPass::Continue | OpticalPass::Unified, ..)
        );
        self.caustic &= matches!(pass, GBuffer(_) | Probe(_));
        self.scattering &= matches!(
            pass,
            Probe(false) | Optics(_, OpticalPass::Unified | OpticalPass::Continue, ..)
        );
        self.daylight &= matches!(pass, GBuffer(_) | Direct(_));
        if self.daylight
            || matches!(pass, Reconstructed(true, _))
            || matches!(pass, CausticPilot | CausticTrace | OpticalLightTrace)
            || (matches!(pass, GBuffer(_) | Direct(_)) && self.proposals == Proposals::Pool)
        {
            self.proposals = Proposals::Direct;
        }
        self
    }
}

macro_rules! shader {
    ($name:literal) => {
        include_str!(concat!("../../../../../shaders/hybrid/", $name, ".hlsli"))
    };
}
macro_rules! shared {
    ($name:literal) => {
        include_str!(concat!(
            "../../../../../shaders/sampling/scene/",
            $name,
            ".hlsli"
        ))
    };
}

impl Pass {
    pub fn scene(self) -> bool {
        matches!(
            self,
            Self::GBuffer(_)
                | Self::Direct(_)
                | Self::Probe(_)
                | Self::CausticPilot
                | Self::CausticTrace
                | Self::OpticalLightTrace
                | Self::Optics(..)
                | Self::Reconstructed(true, _)
        )
    }
    pub fn grid(self) -> bool {
        matches!(
            self,
            Self::Clear
                | Self::Seed
                | Self::Ascend
                | Self::Descend
                | Self::Probe(_)
                | Self::Deposit
                | Self::Merge
                | Self::Convolve(_)
                | Self::Lookup
        )
    }
    pub fn function(self) -> (&'static str, &'static str) {
        use Pass::*;
        match self {
            Samples => ("build_pool", "Hybrid light pool"),
            GBuffer(_) => ("initialize", "Hybrid surfaces and temporal ReSTIR"),
            Direct(_) => ("shade_lights", "Hybrid spatial ReSTIR and visibility"),
            ShadowSignal => ("pack_shadow", "Hybrid SIGMA input"),
            Ambient(..) => ("surface_shadows", "Hybrid contact and GTAO"),
            DiffuseSignal => ("pack_diffuse", "Hybrid NRD diffuse input"),
            Clear => ("clear_cache", "Split clear"),
            Seed => ("seed_cache", "Split surface allocation"),
            Ascend => ("count_rays", "Split count"),
            Descend => ("prefix_rays", "Split ray offsets"),
            Probe(_) => ("trace_sample", "Split trace"),
            Deposit => ("scatter_sample", "Split deposit"),
            Merge => ("merge_cones", "Split cone merge"),
            Convolve(_) => ("integrate_normals", "Split irradiance"),
            Lookup => ("read_irradiance", "Split gather"),
            CausticClear => ("clear_caustic", "Hybrid caustic clear"),
            CausticPilot => ("plan_caustic", "Hybrid caustic pilot"),
            CausticPrefix => ("prefix_caustic", "Hybrid caustic distribution"),
            CausticTrace => ("trace_caustic", "Hybrid caustic light paths"),
            OpticalLightClear => ("clear_optical_light", "Hybrid optical light grid clear"),
            OpticalLightTrace => ("trace_optical_light", "Hybrid optical light paths"),
            Base { .. } => ("shade_base", "Hybrid light composition"),
            Optics(_, OpticalPass::Continue, ..) => {
                ("trace_optical", "Hybrid optical continuation")
            }
            Optics(..) => ("trace_optical", "Hybrid reflections"),
            Resolve(..) => ("prepare_reflections", "Hybrid specular resolve"),
            Compose(..) => ("combine_layers", "Hybrid optical composition"),
            Temporal => ("tsr", "Hybrid temporal reconstruction"),
            Guides(..) => ("prepare_display", "Hybrid reconstruction guides"),
            Reconstructed(..) => ("finish_display", "Hybrid reconstruction output"),
        }
    }
    pub fn buffer_only(self) -> bool {
        self.grid() && !matches!(self, Self::Probe(_) | Self::Lookup)
            || matches!(
                self,
                Self::Guides(..)
                    | Self::CausticClear
                    | Self::CausticPilot
                    | Self::CausticPrefix
                    | Self::CausticTrace
                    | Self::OpticalLightClear
                    | Self::OpticalLightTrace
                    | Self::ShadowSignal
                    | Self::DiffuseSignal
                    | Self::Resolve(true, _, _, _)
            )
    }
    // Returned in dispatch order. HLSL register allocation and texture formats
    // are owned by the shared native sampling backend.
    pub fn slots(self) -> Vec<&'static str> {
        use Pass::*;
        let mut bindings = Vec::new();
        let a = &mut bindings;
        let guides = [
            "hy_motion_out",
            "hy_normal_out",
            "hy_depth_out",
            "hy_signal_out",
        ];
        match self {
            Samples => a.extend(["light_distribution", "sky", "emitters"]),
            GBuffer(history) => {
                a.push("receivers");
                if history {
                    a.extend(["old_g", "prior_di"]);
                }
                a.push("feedback_out");
            }
            Direct(_) => a.extend([
                "receivers",
                "gb",
                "fresh_di",
                "secondary_out",
                "moments_out",
            ]),
            ShadowSignal | DiffuseSignal => {
                a.extend(["receivers", "gb", "signal_in"]);
                a.extend(guides);
            }
            Ambient(filtered, _) => {
                a.extend(["receivers", "gb", "sun"]);
                if filtered {
                    a.push("hy_filtered");
                }
            }
            Clear => (),
            Ascend | Descend | Merge | Convolve(false) => a.push("receivers"),
            Convolve(true) => a.extend(["receivers", "prior_probes"]),
            Seed | Probe(_) | Lookup => a.extend(["receivers", "gb"]),
            Deposit => a.extend(["receivers", "gb", "samples"]),
            CausticClear | CausticPilot | CausticPrefix => a.push("photon_grid"),
            CausticTrace => a.extend(["receivers", "gb", "photon_grid"]),
            OpticalLightClear | OpticalLightTrace => a.push("optical_light_grid"),
            Base {
                diffuse,
                indirect,
                caustic,
            } => {
                a.extend(["receivers", "gb", "sun", "visibility", "di", "glints"]);
                if diffuse {
                    a.push("hy_filtered");
                }
                if indirect {
                    a.push("bounce");
                }
                if caustic {
                    a.push("photon_grid");
                }
            }
            Optics(_, kind, psr, coverage) => {
                a.extend(["receivers", "gb", "base"]);
                if kind == OpticalPass::Unified {
                    a.push("guide_out");
                }
                if psr {
                    a.extend(["psr_out", "prior_pose"]);
                }
                if coverage {
                    a.push("coverage_receivers_out");
                }
            }
            Resolve(nrd, psr, _, confidence) => {
                a.extend(["receivers", "gb", "reflected"]);
                if nrd {
                    a.push("transmitted");
                    if psr {
                        a.push("optical_psr");
                    }
                    a.extend(guides);
                    if confidence {
                        a.push("hy_confidence_out");
                    }
                }
            }
            Compose(nrd, psr, caustic) => {
                a.extend(["receivers", "gb", "base", "reflected", "transmitted"]);
                a.push(if nrd { "hy_filtered" } else { "resolved" });
                if psr {
                    a.push("optical_psr");
                }
                if caustic {
                    a.push("photon_grid");
                }
            }
            Temporal => a.extend(["receivers", "gb", "hdr", "old_g", "previous_hdr"]),
            Guides(virtual_hit, _) => {
                a.extend(["receivers", "gb", "hdr"]);
                if virtual_hit {
                    a.push("optical_psr");
                }
                a.extend(["hy_motion_out", "hy_depth_out", "hy_hdr_out"]);
            }
            Reconstructed(refraction, mirror_history) => {
                a.push("hy_upscaled");
                if refraction || mirror_history {
                    a.extend(["hdr", "display_motion"]);
                }
                if refraction {
                    a.extend(["receivers", "coverage_receivers"]);
                }
            }
        }
        bindings
    }
}

#[derive(Default)]
pub(super) struct Programs {
    compiled: HashMap<(Pass, LightingTypes), Kernel>,
}
struct Kernel {
    layout: Layout,
    dimensions: [u32; 2],
    point: Option<pbr::PointPathShader>,
    code: ShaderPipeline,
}
impl Programs {
    pub fn obtain(
        &mut self,
        stage: Pass,
        size: [u32; 2],
        layout: Layout,
        point: Option<pbr::PointPathShader>,
        features: LightingTypes,
    ) -> Result<&ShaderPipeline> {
        let features = features.for_pass(stage);
        let layout = if stage.scene() {
            layout
        } else {
            Layout::default()
        };
        let point = point.filter(|_| stage.scene());
        let key = (stage, features);
        if self
            .compiled
            .get(&key)
            .is_none_or(|c| c.dimensions != size || !c.layout.supports(layout) || c.point != point)
        {
            let code = build(stage, size, layout, point, features)?;
            self.compiled.insert(
                key,
                Kernel {
                    layout,
                    dimensions: size,
                    point,
                    code,
                },
            );
        }
        Ok(&self.compiled[&key].code)
    }
}

fn build(
    stage: Pass,
    size: [u32; 2],
    layout: Layout,
    point: Option<pbr::PointPathShader>,
    features: LightingTypes,
) -> Result<ShaderPipeline> {
    use Pass::*;
    let scene = stage.scene();
    let layout = if scene { layout } else { Layout::default() };
    let mut inputs = vec!["raw_data"];
    inputs.extend(stage.slots());
    if features.optical_light_density {
        inputs.push("optical_light_grid");
    }
    if stage.grid() {
        inputs.extend(["frame_grid", "path_state"]);
    }
    let mut source = String::new();
    let pooled = features.proposals == Proposals::Pool;
    let mut define =
        |name: &str, val: bool| writeln!(source, "#define {name} {}", u8::from(val)).unwrap();
    define(
        "REFRACTION_PSR",
        matches!(
            stage,
            Optics(_, _, true, _) | Resolve(true, true, _, _) | Compose(true, true, _)
        ),
    );
    define("HISTORY", matches!(stage, GBuffer(true)));
    define("PROBE_HISTORY", matches!(stage, Convolve(true)));
    define("NEIGHBORS", matches!(stage, Direct(true)));
    define("WITH_AO", matches!(stage, Ambient(_, true)));
    define(
        "EXTERNAL",
        matches!(
            stage,
            Ambient(true, _)
                | Resolve(true, _, _, _)
                | Compose(true, ..)
                | Base { diffuse: true, .. }
        ),
    );
    define("INDIRECT", matches!(stage, Base { indirect: true, .. }));
    define("DISPLAY_PSR", matches!(stage, Guides(true, _)));
    define(
        "VALIDATE_MIRROR_HISTORY",
        matches!(stage, Reconstructed(_, true)),
    );
    define(
        "TRANSMISSION_BIAS",
        matches!(stage, Guides(true, true) | Reconstructed(true, _)),
    );
    define(
        "RECORD_REFRACTION_RECEIVER",
        matches!(stage, Optics(_, _, _, true)),
    );
    define("HAVE_G", inputs.contains(&"gb"));
    define("HAVE_HITS", inputs.contains(&"receivers"));
    define("HAVE_SCENE", scene);
    define("LIGHT_POOL", pooled);
    define("DAYLIGHT_PRIMARY", features.daylight);
    define(
        "START_REFLECTION",
        matches!(stage, Optics(_, OpticalPass::Reflect, ..)),
    );
    define(
        "CONTINUE_GLASS",
        matches!(stage, Optics(_, OpticalPass::Continue, ..)),
    );
    define("TRACE_MIRROR", matches!(stage, Probe(true)));
    define("SKIP_SCREEN", matches!(stage, Optics(false, ..)));
    define("WITH_VOLUME", features.scattering);
    define("OPTICAL_LIGHT_DENSITY", features.optical_light_density);
    define("CLOSED_MEDIA", features.enclosed);
    define("HY_SHEET_GUIDES", features.sheets);
    define("PRISM", features.dispersion);
    define(
        "CAUSTIC_PROBE",
        features.caustic && matches!(stage, Probe(_)),
    );
    define(
        "CAUSTIC_PRIMARY",
        features.caustic && matches!(stage, GBuffer(_)),
    );
    define("CAUSTIC_IMAGE", matches!(stage, Base { caustic: true, .. }));
    define("CAUSTIC_REFLECTION", matches!(stage, Compose(_, _, true)));
    define("HAS_MIRROR", features.mirrors);
    define("TI_NO_SCATTERING", !features.scattering);
    define("TI_FLAT_SKY", features.proposals == Proposals::ConstantSky);
    define("TI_NO_MAPS", layout.pages == 0);
    define("TI_POINT_PROGRAM", point.is_some());
    define(
        "TI_POINT_EMISSION",
        point.is_some_and(|p| p.emission.is_some()),
    );
    define("TI_INTEGRATE", scene);
    define("HAVE_SIGNAL_OUT", inputs.contains(&"hy_signal_out"));
    define("HAVE_CONFIDENCE_OUT", inputs.contains(&"hy_confidence_out"));
    define(
        "OPTICAL_SHADOW_MOTION",
        matches!(stage, Resolve(true, true, true, _)),
    );
    define("EXTENDED_IDS", features.format == SurfaceLayout::Full);
    if features.surface == Surface::CoreRepeat {
        source.push_str(
            "#define FIXED_MATERIAL 1\n#define TI_CORE_MAPS 1\n#define TI_CORE_REPEAT 1\n",
        );
    }
    if features.basic_vertices {
        source.push_str("#define TI_BASIC_VERTEX 1\n#define TI_UNIFORM_POSE_STRIDE 1\n");
    }
    if features.cutouts == Cutouts::IndexedBlock {
        source.push_str("#define TI_INDEXED_CUTOUTS 1\n#define TI_BLOCK_CUTOUTS 1\n");
    }
    let label = stage.function().0;
    writeln!(source, "#define STAGE_{label} 1").unwrap();
    if features.optical_light_density || matches!(stage, OpticalLightClear | OpticalLightTrace) {
        writeln!(
            source,
            "#define OPTICAL_LIGHT_BUCKETS {OPTICAL_LIGHT_BUCKETS}u"
        )
        .unwrap();
        writeln!(source, "#define OPTICAL_LIGHT_SLOTS {OPTICAL_LIGHT_SLOTS}u").unwrap();
        let count = OPTICAL_LIGHT_EXTENT[0] * OPTICAL_LIGHT_EXTENT[1];
        writeln!(source, "#define OPTICAL_LIGHT_COUNT {count}u").unwrap();
    }
    if matches!(stage, OpticalLightClear | OpticalLightTrace) {
        writeln!(
            source,
            "#define OPTICAL_LIGHT_WIDTH {}u",
            OPTICAL_LIGHT_EXTENT[0]
        )
        .unwrap();
    }
    if stage == CausticTrace {
        writeln!(
            source,
            "#define PHOTON_EXTENT uint2({}u,{}u)",
            size[0], size[1]
        )
        .unwrap();
    }
    if matches!(stage, CausticPilot | CausticPrefix | CausticTrace) {
        writeln!(source, "#define CAUSTIC_GUIDE_SIDE {CAUSTIC_GUIDE_SIDE}u").unwrap();
    }
    if matches!(stage, CausticPilot | CausticTrace) {
        let knots = super::caustic_observer::D65_RGB.len();
        writeln!(source, "#define CAUSTIC_OBSERVER_KNOTS {knots}u").unwrap();
    }
    if scene {
        inputs.extend(["emitters", "light_distribution", "sky"]);
        if pooled {
            inputs.push("light_pool");
        }
        if features.daylight && matches!(stage, GBuffer(_)) {
            inputs.push("daylight_background");
        }
        layout.append_inputs(&mut inputs, true);
        source.push_str("#define TI_PREFIX 4\n#define TI_OPTICAL_INTERFACE_ONLY 1\n");
        if matches!(stage, Probe(_) | Optics(..)) {
            source.push_str("#define TI_RESOLVE_AT_MATERIAL 1\n");
            if features.enclosed && !features.dispersion && point.is_none() {
                // H73. Query materials have one immutable IOR per
                // instance here. Wavelength-dependent and procedural
                // paths retain the indices captured at each entrance.
                source.push_str("#define HY_MEDIA_TOP_IOR 1\n");
            }
        }
        source.push_str(QUERY);
        if matches!(stage, Optics(_, _, true, _)) && !layout.software {
            source.push_str(shared!("motion"));
        }
        source.push_str("\n#define TI_POINT_PARAM(i) asfloat(TI_RAW(43u+(i)))\n#define TI_POINT_COUNT (TI_RAW(41u).x)\n#define TI_POINT_ROW(i) TI_RAW(56u+(i))\n#define TI_POINT_WORD(i) TI_RAW_WORD(56u,i)\n");
        if let Some(code) = point {
            writeln!(
                source,
                "\n{}\n{}",
                code.emission.unwrap_or_default(),
                code.path
            )
            .unwrap();
        }
        source.push_str(material::PATH_SURFACE);
        source.push_str(light_distribution::ADDRESS);
        source.push_str(shared!("env_draw"));
        source.push_str(shared!("light_pdf"));
        source.push_str(shared!("emitter_map"));
        source.push_str(shared!("light_segment"));
        source.push_str(shared!("nee_global"));
        source.push_str(shared!("media"));
        source.push_str(shared!("medium_transport"));
        source.push_str(shared!("bsdf"));
    } else {
        source.push_str("\n// TI_SCENE_FUNCTIONS\n");
        if stage == Samples {
            source.push_str(light_distribution::ADDRESS);
            source.push_str(shared!("env_draw"));
            source.push_str(shared!("nee_global"));
        }
    }
    source.push_str(shader!("frame/uniforms"));
    if scene {
        source.push_str(shader!("frame/surface"));
        source.push_str(shader!("direct/connection"));
        if matches!(stage, Direct(_)) {
            source.push_str(shader!("direct/key_shadow"));
        }
    }
    if stage.grid() {
        source.push_str(shader!("split/layout"));
    }
    if features.optical_light_density || matches!(stage, OpticalLightClear | OpticalLightTrace) {
        source.push_str(shader!("optical/light_density"));
    }
    if matches!(
        stage,
        Probe(_) | Optics(..) | CausticPilot | CausticTrace | OpticalLightTrace
    ) {
        source.push_str(shader!("optical/screen"));
        if features.scattering {
            source.push_str(shader!("optical/volume"));
        }
        if matches!(stage, Optics(_, _, true, _)) {
            source.push_str(shader!("optical/refraction_psr"));
        }
        source.push_str(shader!("optical/transport"));
    }
    if matches!(stage, Reconstructed(true, _)) {
        source.push_str(shader!("optical/transport"));
        source.push_str(shader!("optical/coverage"));
    }
    if matches!(
        stage,
        ShadowSignal
            | DiffuseSignal
            | Resolve(true, _, _, _)
            | Compose(true, ..)
            | Ambient(true, _)
            | Base { diffuse: true, .. }
    ) {
        source.push_str(shader!("reconstruction/nrd"));
    }
    source.push_str(match stage {
        Samples => shader!("direct/presample"),
        GBuffer(_) | Direct(_) => shader!("direct/restir"),
        ShadowSignal | DiffuseSignal => shader!("reconstruction/lighting"),
        Ambient(..) => shader!("visibility/ambient"),
        Clear | Seed | Ascend | Descend => shader!("split/allocation"),
        Probe(_) => shader!("split/trace"),
        Deposit => shader!("split/deposit"),
        Merge | Convolve(_) | Lookup => shader!("split/integrate"),
        CausticClear | CausticPilot | CausticPrefix | CausticTrace => shader!("optical/caustic"),
        Base { .. } => shader!("frame/lighting"),
        Optics(..) => shader!("optical/reflections"),
        OpticalLightClear => "",
        OpticalLightTrace => shader!("optical/light_walk"),
        Resolve(..) | Compose(..) => shader!("optical/composite"),
        Temporal | Guides(..) | Reconstructed(..) => shader!("reconstruction/display"),
    });
    let body = format!(
        "if(all(p<uint2({}u,{}u))) {label}(p);\n}}\n",
        size[0], size[1]
    );
    let launch = if stage.buffer_only() {
        Launch::BufferUpdate
    } else if features.ray_generation {
        Launch::RayGeneration
    } else {
        Launch::Compute("")
    };
    let program = lighting_kernel(
        size,
        &inputs,
        &resident::prelude(&source),
        launch,
        &body,
        layout,
    )?;
    // The source entry and the native execution metadata form one ABI
    // [H16]. DispatchRaysIndex must be compiled as a library entry.
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    if features.ray_generation {
        use crate::native::runtime::program_shader::KernelExecution;
        use crate::shared::shader::ShaderKernelCode;
        let mut rays = program;
        for pass in std::rc::Rc::make_mut(&mut rays.passes) {
            if let ShaderKernelCode::Source { execution, .. } = &mut pass.kernel.code {
                *execution = KernelExecution::RayGeneration;
            }
        }
        return Ok(rays);
    }
    Ok(program)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::runtime::program_shader::{dxc, pipeline};
    #[test]
    fn hybrid_reprojected_light_reservoirs_compile_for_both_traversals() {
        for software in [true, false] {
            let layout = Layout {
                meshes: 2,
                software,
                opacity: true,
                masks: 1,
                pages: 1,
                transport_masks: true,
                ..Default::default()
            };
            for stage in [Pass::GBuffer(true), Pass::Direct(true), Pass::Samples] {
                let kind = LightingTypes {
                    proposals: Proposals::Pool,
                    ..Default::default()
                }
                .for_pass(stage);
                check(
                    &build(stage, [64, 48], layout, None, kind).unwrap(),
                    stage.function().1,
                );
            }
        }
    }

    #[test]
    fn hybrid_split_stages_compile_for_both_targets() {
        for stage in [
            Pass::Clear,
            Pass::Seed,
            Pass::Ascend,
            Pass::Descend,
            Pass::Probe(true),
            Pass::Deposit,
            Pass::Merge,
            Pass::Convolve(false),
            Pass::Convolve(true),
            Pass::Lookup,
        ] {
            let scene = Layout {
                meshes: 1,
                software: true,
                ..Default::default()
            };
            let kernel = build(stage, [73, 51], scene, None, LightingTypes::default()).unwrap();
            check(&kernel, stage.function().1);
        }
    }

    #[test]
    fn hybrid_spectral_observer_integrates_to_neutral_white() {
        let data = super::super::caustic_observer::D65_RGB;
        assert_eq!(data.first().unwrap()[3], 0.);
        assert_eq!(data.last().unwrap()[3], 1.);
        let mut integral = [0.0f64; 3];
        for [lo, hi] in data.array_windows::<2>() {
            assert!(hi[3] > lo[3]);
            assert!(lo.iter().chain(hi).all(|v| v.is_finite()));
            for (channel, sum) in integral.iter_mut().enumerate() {
                *sum += 0.5 * (f64::from(lo[channel]) + f64::from(hi[channel]));
            }
        }
        for (channel, value) in integral.into_iter().enumerate() {
            assert!((value - 1.).abs() < 1.0e-6);
            assert!(data.iter().any(|v| v[channel] < 0.));
        }
    }

    #[test]
    fn hybrid_caustic_stages_compile_for_both_traversals() {
        for software in [true, false] {
            let scene = Layout {
                meshes: 2,
                software,
                ..Layout::default()
            };
            let types = LightingTypes {
                enclosed: true,
                dispersion: true,
                caustic: true,
                ..LightingTypes::default()
            };
            let optics = if software {
                OpticalPass::Unified
            } else {
                OpticalPass::Continue
            };
            for stage in [
                Pass::CausticClear,
                Pass::CausticPilot,
                Pass::CausticPrefix,
                Pass::CausticTrace,
                Pass::Optics(false, optics, true, false),
                Pass::GBuffer(false),
                Pass::Probe(true),
                Pass::Base {
                    diffuse: false,
                    indirect: true,
                    caustic: true,
                },
                Pass::Compose(true, true, true),
            ] {
                let kernel = build(stage, [32, 32], scene, None, types.for_pass(stage)).unwrap();
                check(&kernel, stage.function().1);
            }
        }
    }

    #[test]
    fn hybrid_proposals_follow_the_pass_and_execution_mode() {
        let pooled = LightingTypes {
            proposals: Proposals::Pool,
            ray_generation: true,
            ..LightingTypes::default()
        };
        for pass in [
            Pass::GBuffer(true),
            Pass::Probe(false),
            Pass::Optics(false, OpticalPass::Continue, false, false),
        ] {
            let types = pooled.for_pass(pass);
            assert!(types.proposals == Proposals::Pool);
            assert_eq!(types.ray_generation, !matches!(pass, Pass::GBuffer(_)));
            let compute = LightingTypes {
                ray_generation: false,
                ..pooled
            }
            .for_pass(pass);
            assert!(!compute.ray_generation);
            assert!(compute.proposals == Proposals::Pool);
        }
        for pass in [Pass::Samples, Pass::Direct(true), Pass::Merge] {
            let types = pooled.for_pass(pass);
            assert!(types.proposals == Proposals::Direct);
            assert!(!types.ray_generation);
        }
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
                    .for_pass(Pass::Optics(true, OpticalPass::Reflect, false, false))
                    .enclosed
            );
            assert!(
                !types
                    .for_pass(Pass::Optics(true, OpticalPass::Reflect, false, false))
                    .scattering
            );
            let stage = Pass::Optics(
                true,
                if software {
                    OpticalPass::Unified
                } else {
                    OpticalPass::Continue
                },
                true,
                false,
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
    fn hybrid_refraction_coverage_compiles_for_both_traversals() {
        for (software, opacity) in [(false, false), (true, false), (false, true), (true, true)] {
            let layout = Layout {
                meshes: 2,
                software,
                pages: if opacity { 1 } else { 0 },
                masks: 1,
                opacity,
                transport_masks: true,
                ..Layout::default()
            };
            let optical = if software {
                OpticalPass::Unified
            } else {
                OpticalPass::Continue
            };
            for stage in [
                Pass::Optics(false, optical, true, true),
                Pass::Guides(true, false),
                Pass::Reconstructed(true, true),
                Pass::Reconstructed(false, true),
            ]
            .into_iter()
            .chain((!software).then_some(Pass::Optics(
                false,
                OpticalPass::Reflect,
                true,
                false,
            ))) {
                let types = LightingTypes {
                    enclosed: true,
                    ..Default::default()
                }
                .for_pass(stage);
                check(
                    &build(stage, [24, 16], layout, None, types).unwrap(),
                    stage.function().1,
                );
            }
        }
    }

    #[test]
    fn hybrid_optical_light_density_compiles_for_both_traversals() {
        for software in [false, true] {
            let layout = Layout {
                meshes: 2,
                software,
                ..Layout::default()
            };
            let optical = if software {
                OpticalPass::Unified
            } else {
                OpticalPass::Continue
            };
            for stage in [
                Pass::OpticalLightClear,
                Pass::OpticalLightTrace,
                Pass::Optics(false, optical, true, true),
            ] {
                let features = LightingTypes {
                    enclosed: true,
                    optical_light_density: true,
                    ..LightingTypes::default()
                }
                .for_pass(stage);
                let kernel = build(stage, [24, 16], layout, None, features)
                    .unwrap_or_else(|error| panic!("{stage:?}, software={software}: {error}"));
                check(&kernel, stage.function().1);
            }
        }
    }

    #[test]
    fn hybrid_probe_emits_only_verified_geometry_and_material_specializations() {
        let layout = Layout {
            meshes: 8,
            pages: 1,
            masks: 1,
            opacity: true,
            transport_masks: true,
            ..Default::default()
        };
        let general = LightingTypes {
            sheets: true,
            enclosed: true,
            ray_generation: true,
            ..Default::default()
        };
        let specialized = LightingTypes {
            surface: Surface::CoreRepeat,
            cutouts: Cutouts::IndexedBlock,
            basic_vertices: true,
            ..general
        };
        let stage = Pass::Probe(true);
        for (features, enabled) in [(general, false), (specialized, true)] {
            let kernel = build(stage, [24, 16], layout, None, features.for_pass(stage)).unwrap();
            check(&kernel, stage.function().1);
            let crate::shared::shader::ShaderKernelCode::Source { native, .. } =
                &kernel.passes()[0].kernel.code
            else {
                unreachable!()
            };
            let source = native.get().unwrap().text(false).unwrap();
            for flag in [
                "#define FIXED_MATERIAL 1",
                "#define TI_CORE_MAPS 1",
                "#define TI_CORE_REPEAT 1",
                "#define TI_BASIC_VERTEX 1",
                "#define TI_UNIFORM_POSE_STRIDE 1",
                "#define TI_INDEXED_CUTOUTS 1",
                "#define TI_BLOCK_CUTOUTS 1",
            ] {
                assert_eq!(source.contains(flag), enabled, "{flag}");
            }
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
                    Pass::Optics(true, OpticalPass::Reflect, false, false),
                    Pass::Optics(true, OpticalPass::Continue, true, true),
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
                Pass::Ambient(false, false),
                Pass::Ambient(true, false),
                Pass::Ambient(false, true),
                Pass::Ambient(true, true),
                Pass::Probe(false),
                Pass::Probe(true),
                Pass::Merge,
                Pass::ShadowSignal,
                Pass::DiffuseSignal,
                Pass::Base {
                    diffuse: true,
                    indirect: true,
                    caustic: false,
                },
                Pass::Base {
                    diffuse: true,
                    indirect: false,
                    caustic: false,
                },
                Pass::Base {
                    diffuse: false,
                    indirect: true,
                    caustic: false,
                },
                Pass::Base {
                    diffuse: false,
                    indirect: false,
                    caustic: false,
                },
                Pass::Optics(false, OpticalPass::Unified, true, true),
                Pass::Optics(true, OpticalPass::Unified, false, false),
                Pass::Resolve(false, false, false, false),
                Pass::Resolve(true, true, true, true),
                Pass::Resolve(true, true, true, false),
                Pass::Compose(false, false, false),
                Pass::Compose(true, true, false),
                Pass::Temporal,
                Pass::Guides(false, false),
                Pass::Guides(true, false),
                Pass::Guides(true, true),
                Pass::Reconstructed(false, false),
                Pass::Reconstructed(true, false),
            ] {
                let kernel = build(stage, [17, 13], scene, None, LightingTypes::default()).unwrap();
                check(&kernel, stage.function().1);
            }
        }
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
