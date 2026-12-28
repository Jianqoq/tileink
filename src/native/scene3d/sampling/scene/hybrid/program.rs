//! Shader declarations and recording share one ordered list of inputs per stage.
use super::super::{Layout, QUERY, light_distribution, material};
use super::{Result, invalid, pbr};
use crate::ShaderPipeline;
use crate::scene3d::sampling::{program::lighting_kernel, resident};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Pass {
    GBuffer,
    Initial,
    Spatial,
    Direct,
    Ambient(bool),
    DenoiseGuides,
    Penumbra,
    Diffuse,
    Specular,
    Probe,
    Merge,
    Gather,
    Base(bool),
    Optics,
    Resolve,
    Compose(bool),
    Temporal,
    Guides,
    Reconstructed,
}

#[derive(Default)]
pub(super) struct Programs {
    cached: HashMap<Pass, Program>,
}
struct Program {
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
        if self
            .cached
            .get(&pass)
            .is_none_or(|old| !old.scene.supports(scene) || old.point != point || old.size != size)
        {
            let pipeline = build(pass, size, scene, point)?;
            self.cached.insert(
                pass,
                Program {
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
            Self::GBuffer => &["receivers"],
            Self::Initial => &["receivers", "gbuf", "previous_g", "previous_di"],
            Self::Spatial | Self::Direct => &["receivers", "gbuf", "current_di"],
            Self::DenoiseGuides => &[
                "receivers",
                "gbuf",
                "hy_motion_out",
                "hy_normal_out",
                "hy_depth_out",
            ],
            Self::Penumbra | Self::Diffuse => &["gbuf", "sunlight", "hy_signal_out"],
            Self::Specular => &["gbuf", "resolved", "hy_signal_out"],
            Self::Ambient(_) => &["receivers", "gbuf", "sunlight"],
            Self::Probe => &["receivers", "gbuf", "frame_grid"],
            Self::Merge => &["receivers", "gbuf", "frame_grid", "cache_read"],
            Self::Gather => &["receivers", "gbuf", "frame_grid", "bounce_ray"],
            Self::Base(_) => &["gbuf", "sunlight", "ambient", "irradiance", "receivers"],
            Self::Optics => &["receivers", "gbuf", "base_hdr"],
            Self::Resolve => &["gbuf", "optical"],
            Self::Compose(_) => &[
                "receivers",
                "gbuf",
                "current_di",
                "sunlight",
                "ambient",
                "irradiance",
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
            Self::Initial | Self::Spatial | Self::Direct | Self::Probe | Self::Optics
        )
    }
    pub const fn geometry(self) -> bool {
        !matches!(
            self,
            Self::Temporal
                | Self::Guides
                | Self::Reconstructed
                | Self::DenoiseGuides
                | Self::Penumbra
                | Self::Specular
                | Self::Diffuse
                | Self::Ambient(_)
                | Self::Merge
                | Self::Gather
                | Self::Base(_)
                | Self::Resolve
        )
    }
    const fn function(self) -> (&'static str, &'static str) {
        match self {
            Self::GBuffer => ("HY_GBUFFER", "hy_gbuffer"),
            Self::Initial => ("HY_INIT", "hy_init"),
            Self::Spatial => ("HY_SPATIAL", "hy_spatial"),
            Self::Direct => ("HY_DIRECT", "hy_direct"),
            Self::DenoiseGuides => ("HY_NRD_GUIDES", "hy_denoise_guides"),
            Self::Penumbra => ("HY_PENUMBRA", "hy_penumbra"),
            Self::Specular => ("HY_SPEC_SIGNAL", "hy_spec_signal"),
            Self::Diffuse => ("HY_DIFF_SIGNAL", "hy_diff_signal"),
            Self::Ambient(_) => ("HY_AMBIENT", "hy_ambient"),
            Self::Probe => ("HY_PROBE", "hy_probe"),
            Self::Merge => ("HY_MERGE", "hy_merge_intervals"),
            Self::Gather => ("HY_GATHER", "hy_gather"),
            Self::Base(_) => ("HY_BASE", "hy_base"),
            Self::Optics => ("HY_OPTICS", "hy_optics"),
            Self::Resolve => ("HY_RESOLVE", "hy_resolve"),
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
        Pass::Ambient(true) | Pass::Base(true) | Pass::Compose(true)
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
    if pass.geometry() {
        header.push_str(shader!("surface"));
    }
    if pass.lighting() {
        header.push_str(light_distribution::ADDRESS);
        header.push_str(LIGHTS);
        header.push_str(shader!("lighting"));
        header.push_str(shader!("reservoir"));
    }
    if matches!(pass, Pass::Probe | Pass::Merge | Pass::Gather) {
        header.push_str(shader!("cascades"));
    }
    if matches!(pass, Pass::Base(_) | Pass::Resolve) {
        header.push_str(shader!("resolve"));
    }
    if pass == Pass::Optics {
        header.push_str(concat!(
            "\n#define TI_OPTICAL_INTERFACE_ONLY 1\n",
            include_str!("../../../../../shaders/sampling/scene/media.hlsli"),
            include_str!("../../../../../shaders/sampling/scene/bsdf.hlsli"),
            include_str!("../../../../../shaders/sampling/scene/medium_transport.hlsli"),
        ));
        header.push_str(shader!("optics"));
    }
    if matches!(
        pass,
        Pass::DenoiseGuides | Pass::Penumbra | Pass::Specular | Pass::Diffuse
    ) {
        header.push_str(shader!("denoise"));
    }
    if matches!(pass, Pass::Compose(_)) {
        header.push_str(shader!("compose"));
    }
    if matches!(pass, Pass::Ambient(_)) {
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
    let launch = if matches!(
        pass,
        Pass::Merge
            | Pass::Guides
            | Pass::DenoiseGuides
            | Pass::Penumbra
            | Pass::Specular
            | Pass::Diffuse
    ) {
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
                Pass::GBuffer,
                Pass::Initial,
                Pass::Spatial,
                Pass::Direct,
                Pass::Ambient(false),
                Pass::Ambient(true),
                Pass::DenoiseGuides,
                Pass::Penumbra,
                Pass::Diffuse,
                Pass::Specular,
                Pass::Probe,
                Pass::Merge,
                Pass::Gather,
                Pass::Base(false),
                Pass::Base(true),
                Pass::Optics,
                Pass::Resolve,
                Pass::Compose(false),
                Pass::Compose(true),
                Pass::Temporal,
                Pass::Guides,
                Pass::Reconstructed,
            ] {
                let kernel = build(stage, [17, 13], scene, None).unwrap();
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
