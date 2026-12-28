//! Shader declarations and recording share one ordered list of inputs per stage.
use super::super::{Layout, QUERY, light_distribution, material};
use super::{Result, invalid, pbr};
use crate::ShaderPipeline;
use crate::scene3d::sampling::{program::lighting_kernel, resident};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Pass {
    GBuffer(bool),
    Direct(bool),
    Ambient(bool, bool),
    Probe,
    Merge,
    DiffuseSignal,
    Base { diffuse: bool, indirect: bool },
    Optics(bool),
    Resolve(bool),
    Compose(bool),
    Temporal,
    Guides,
    Reconstructed,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Surface {
    #[default]
    General,
    PointColor,
    PointDielectric,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Cutouts {
    #[default]
    General,
    Point,
    IndexedPoint,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct LightingTypes {
    pub compact: bool,
    pub surface: Surface,
    pub cutouts: Cutouts,
    pub directional: bool,
    pub flat_sky: bool,
}
impl LightingTypes {
    fn for_pass(self, pass: Pass) -> Self {
        let mut types = if pass.lighting() {
            self
        } else {
            Self::default()
        };
        let surfaces = matches!(pass, Pass::GBuffer(_) | Pass::Probe | Pass::Optics(_));
        types.compact = self.compact && pass != Pass::Reconstructed;
        types.surface = if surfaces {
            self.surface
        } else {
            Surface::General
        };
        types
    }

    fn define(self, header: &mut String) {
        if self.compact {
            header.push_str("#define HY_COMPACT 1\n");
        }
        if self.surface != Surface::General {
            header.push_str("#define TI_POINT_COLOR 1\n");
            if self.surface == Surface::PointDielectric {
                header.push_str("#define TI_ATLAS_DIELECTRIC 1\n");
            }
        }
        if self.cutouts != Cutouts::General {
            header.push_str("#define TI_POINT_CUTOUTS 1\n");
            if self.cutouts == Cutouts::IndexedPoint {
                header.push_str("#define TI_INDEXED_CUTOUTS 1\n");
            }
        }
        if self.directional {
            header.push_str("#define TI_DIRECTIONAL_ANALYTICS 1\n");
        }
        if self.flat_sky {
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
    pub const fn inputs(self) -> &'static [&'static str] {
        match self {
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
            Self::Ambient(_, false) => &[
                "receivers",
                "gbuf",
                "sunlight",
                "next_queue",
                "feedback_out",
            ],
            Self::Ambient(_, true) => &[
                "receivers",
                "gbuf",
                "sunlight",
                "next_queue",
                "feedback_out",
                "hy_signal_out",
            ],
            Self::Probe => &[
                "receivers",
                "gbuf",
                "frame_grid",
                "next_queue",
                "feedback_out",
            ],
            Self::DiffuseSignal => &[
                "gbuf",
                "sunlight",
                "ambient",
                "receivers",
                "frame_grid",
                "bounce_ray",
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
            Self::Optics(_) => &[
                "receivers",
                "gbuf",
                "base_hdr",
                "next_queue",
                "feedback_out",
            ],
            Self::Resolve(false) => &["gbuf", "optical"],
            Self::Resolve(true) => &["gbuf", "optical", "hy_signal_out"],
            Self::Compose(_) => &[
                "receivers",
                "gbuf",
                "sunlight",
                "ambient",
                "base_hdr",
                "optical",
                "resolved",
            ],
            Self::Temporal => &[
                "receivers",
                "gbuf",
                "linear_now",
                "previous_g",
                "previous_hdr",
            ],
            Self::Guides => &[
                "receivers",
                "gbuf",
                "linear_now",
                "hy_motion_out",
                "hy_depth_out",
                "hy_hdr_out",
            ],
            Self::Reconstructed => &["hy_upscaled"],
        }
    }
    pub const fn lighting(self) -> bool {
        matches!(
            self,
            Self::GBuffer(_) | Self::Direct(_) | Self::Probe | Self::Optics(_)
        )
    }
    pub const fn geometry(self) -> bool {
        !matches!(
            self,
            Self::Temporal
                | Self::Guides
                | Self::Reconstructed
                | Self::Ambient(_, _)
                | Self::Merge
                | Self::DiffuseSignal
                | Self::Base { .. }
                | Self::Resolve(_)
        )
    }
    const fn function(self) -> (&'static str, &'static str) {
        match self {
            Self::GBuffer(_) => ("HY_GBUFFER", "hy_init"),
            Self::Direct(_) => ("HY_DIRECT", "hy_direct"),
            Self::Ambient(_, _) => ("HY_AMBIENT", "hy_ambient"),
            Self::Probe => ("HY_PROBE", "hy_probe"),
            Self::DiffuseSignal => ("HY_COMBINED", "hy_diffuse_signal"),
            Self::Merge => ("HY_MERGE", "hy_merge_intervals"),
            Self::Base { .. } => ("HY_BASE", "hy_base"),
            Self::Optics(_) => ("HY_OPTICS", "hy_optics"),
            Self::Resolve(_) => ("HY_RESOLVE", "hy_resolve"),
            Self::Compose(_) => ("HY_COMPOSE", "hy_compose"),
            Self::Temporal => ("HY_TEMPORAL", "hy_temporal"),
            Self::Guides => ("HY_GUIDES", "hy_guides"),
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
    inputs.extend_from_slice(pass.inputs());
    let filtered = matches!(
        pass,
        Pass::Ambient(true, _)
            | Pass::Base { diffuse: true, .. }
            | Pass::Compose(true)
            | Pass::Optics(true)
    );
    if filtered {
        inputs.push("hy_filtered");
    }
    if pass.lighting() {
        inputs.extend(["emitters", "light_distribution", "sky"]);
    }
    if pass.geometry() {
        layout.append_inputs(&mut inputs, true);
    }
    let (selector, entry) = pass.function();
    let mut header = format!(
        "#define {selector} 1\n#define TI_INTEGRATE 1\n#define TI_PREFIX 4\n\
         #define TI_NO_MAPS {}\n#define HY_TABLE_START {}u\n",
        u32::from(layout.pages == 0),
        super::filters::TABLE_START
    );
    types.define(&mut header);
    if matches!(pass, Pass::GBuffer(_)) {
        header.push_str("#define HY_INIT 1\n");
    }
    if filtered {
        header.push_str("#define HY_FILTERED 1\n");
    }
    if pass.geometry() {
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
    header.push_str(shader!("common"));
    if matches!(
        pass,
        Pass::Direct(true) | Pass::Ambient(_, true) | Pass::Resolve(true)
    ) {
        header.push_str("#define HY_PACK_SIGNAL 1\n");
        header.push_str(shader!("denoise"));
    }
    if pass == Pass::GBuffer(true) {
        header.push_str("#define HY_NRD_GUIDES 1\n");
        header.push_str(shader!("denoise"));
    }
    if pass.geometry() {
        header.push_str(shader!("surface"));
    }
    if pass.lighting() {
        header.push_str(light_distribution::ADDRESS);
        header.push_str(LIGHTS);
        header.push_str(shader!("lighting"));
        header.push_str(shader!("reservoir"));
    }
    if matches!(
        pass,
        Pass::Base { indirect: true, .. } | Pass::DiffuseSignal
    ) {
        header.push_str("#define HY_GATHER 1\n");
    }
    if matches!(
        pass,
        Pass::Ambient(..)
            | Pass::Probe
            | Pass::Merge
            | Pass::Base { indirect: true, .. }
            | Pass::DiffuseSignal
            | Pass::Optics(_)
    ) {
        header.push_str(shader!("work"));
    }
    if matches!(
        pass,
        Pass::Probe | Pass::Merge | Pass::Base { indirect: true, .. } | Pass::DiffuseSignal
    ) {
        header.push_str(shader!("cascades"));
    }
    if matches!(
        pass,
        Pass::Base { .. } | Pass::DiffuseSignal | Pass::Resolve(_)
    ) {
        header.push_str(shader!("resolve"));
    }
    if matches!(pass, Pass::Optics(_)) {
        header.push_str(concat!(
            "\n#define TI_OPTICAL_INTERFACE_ONLY 1\n",
            include_str!("../../../../../shaders/sampling/scene/media.hlsli"),
            include_str!("../../../../../shaders/sampling/scene/bsdf.hlsli"),
            include_str!("../../../../../shaders/sampling/scene/medium_transport.hlsli"),
        ));
        header.push_str(shader!("optics"));
    }
    if matches!(pass, Pass::Compose(_)) {
        header.push_str(shader!("compose"));
    }
    if matches!(pass, Pass::Ambient(_, _)) {
        header.push_str(shader!("occlusion"));
    }
    if pass == Pass::Temporal {
        header.push_str(shader!("temporal"));
    }
    if matches!(pass, Pass::Guides | Pass::Reconstructed) {
        header.push_str(shader!("guides"));
    }
    let bounds = if matches!(pass, Pass::Temporal | Pass::Reconstructed) {
        "TI_RAW(24u).yz"
    } else {
        "settings.region.xy"
    };
    let launch = if matches!(pass, Pass::Merge | Pass::DiffuseSignal | Pass::Guides) {
        crate::scene3d::sampling::program::Launch::BufferUpdate
    } else {
        "".into()
    };
    lighting_kernel(
        size,
        &inputs,
        &resident::prelude(&header),
        launch,
        &format!("if(all(p<{bounds})){entry}(p);}}"),
        layout,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::runtime::program_shader::{dxc, pipeline};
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
            for stage in [
                Pass::GBuffer(false),
                Pass::GBuffer(true),
                Pass::Direct(false),
                Pass::Direct(true),
                Pass::Ambient(false, false),
                Pass::Ambient(true, false),
                Pass::Ambient(false, true),
                Pass::Ambient(true, true),
                Pass::Probe,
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
                Pass::Optics(false),
                Pass::Optics(true),
                Pass::Resolve(false),
                Pass::Resolve(true),
                Pass::Compose(false),
                Pass::Compose(true),
                Pass::Temporal,
                Pass::Guides,
                Pass::Reconstructed,
            ] {
                let kernel = build(stage, [17, 13], scene, None, LightingTypes::default()).unwrap();
                check(&kernel, stage.function().1);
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
}
