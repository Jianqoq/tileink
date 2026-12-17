//! Compile-time transport features and the corresponding shader bindings.
use super::super::{resident, restir::program::indexed_kernel};
use super::reference::ROUTES;
use super::{Layout, Result};
use crate::ShaderPipeline;

// Keep the medium stack and the replay walk out of programs that cannot
// use them. Palette edits and strategy changes participate in this key.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Signals {
    Color,
    Split,
    Training,
}
#[derive(Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "Independent HLSL compilation switches."
)]
pub(super) struct Features {
    pub blue: bool,
    pub optical: bool,
    pub guided: bool,
    pub signals: Signals,
    pub volume: bool,
    pub replay: bool,
    pub wave: bool,
    pub sorted: bool,
    pub photons: bool,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Pass {
    Integrate,
    Shadow,
    Emit,
}
pub(super) fn kernel(
    size: [u32; 2],
    layout: Layout,
    features: Features,
    pass: Pass,
) -> Result<ShaderPipeline> {
    let shadow = pass == Pass::Shadow;
    let emit = pass == Pass::Emit;
    let features = if shadow || emit {
        Features {
            photons: false,
            signals: Signals::Color,
            wave: false,
            sorted: false,
            guided: false,
            optical: false,
            replay: false,
            ..features
        }
    } else {
        features
    };
    let Features {
        blue,
        signals,
        guided,
        optical,
        volume,
        replay,
        wave,
        sorted,
        photons,
    } = features;
    let split = signals != Signals::Color;
    let cache = signals == Signals::Training;
    let mut inputs = vec![
        "emitters",
        "light_tree",
        "sky",
        "raw_data",
        "previous",
        "primary_hits",
        "reservoir_samples",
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
    if split {
        inputs.extend(["prior_signals", "feedback_out"]);
    }
    if optical {
        inputs.extend(["prior_pose", "prior_secondary", "secondary_out"]);
    }
    if guided {
        inputs.extend(["guide_in", "guide_hits", "guide_out"]);
    }
    if cache {
        inputs.extend(["cached_hits", "irradiance"]);
    }
    if shadow {
        inputs.extend(["worklist", "path_state"]);
    }
    if wave {
        inputs.extend(["worklist", "next_queue", "launch", "path_state"]);
    }
    if sorted {
        inputs.push("direct_light");
    }
    layout.append_inputs(&mut inputs, true);
    let header = resident::routed_prelude(
        ROUTES,
        &format!(
            "#define TI_EMIT {}\n#define TI_PHOTONS {}\n#define TI_BLUE_PATH {}\n#define TI_SORTED {}\n#define TI_GUIDING {}\n#define TI_OPTICAL {}\n#define TI_WAVEFRONT {}\n#define TI_PREFIX 4\n#define TI_INTEGRATE 1\n#define TI_NO_MAPS {}\n#define TI_SURFACE_ONLY {}\n#define TI_REPLAY {}\n#define TI_CACHE {}\n#define TI_SIGNALS {}\n{}\n{}\n{}\n{}\n{}",
            u32::from(emit),
            u32::from(photons || emit),
            u32::from(blue),
            u32::from(sorted),
            u32::from(guided),
            u32::from(optical),
            u32::from(wave),
            u32::from(layout.pages == 0),
            u32::from(!volume),
            u32::from(replay),
            u32::from(cache),
            u32::from(split),
            super::QUERY,
            super::material::PATH_SURFACE,
            super::light_tree::ADDRESS,
            super::paths::PATH_LIBRARY,
            concat!(
                include_str!("../../../../shaders/sampling/scene/allocation.hlsli"),
                include_str!("../../../../shaders/sampling/scene/response.hlsli"),
                include_str!("../../../../shaders/sampling/scene/medium_transport.hlsli"),
                include_str!("../../../../shaders/sampling/scene/photometry.hlsli"),
                include_str!("../../../../shaders/sampling/scene/connections.hlsli"),
                include_str!("../../../../shaders/sampling/scene/replay_connection.hlsli"),
                include_str!("../../../../shaders/sampling/scene/signals.hlsli"),
                include_str!("../../../../shaders/sampling/scene/photon.hlsli"),
                include_str!("../../../../shaders/sampling/scene/guiding.hlsli"),
                include_str!("../../../../shaders/sampling/scene/motion.hlsli"),
                include_str!("../../../../shaders/sampling/scene/secondary.hlsli"),
                "\n#if TI_WAVEFRONT\n",
                include_str!("../../../../shaders/sampling/scene/path_queue.hlsli"),
                "\n#endif\n",
                include_str!("../../../../shaders/sampling/scene/continuation.hlsli"),
                "\n#if !TI_EMIT\n",
                include_str!("../../../../shaders/sampling/scene/reference.hlsli"),
                "\n#endif\n"
            )
        ),
    );
    indexed_kernel(
        size,
        &inputs,
        &header,
        "",
        if emit {
            "if(all(p<settings.region.xy)){float4 v=ti_emit_photon(p);TI_STORE(p,v);} }"
        } else if shadow {
            include_str!("../../../../shaders/sampling/scene/shadow_dispatch.hlsli")
        } else {
            include_str!("../../../../shaders/sampling/scene/reference_dispatch.hlsli")
        },
        layout,
    )
}
