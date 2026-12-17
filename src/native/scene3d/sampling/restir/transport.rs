//! Specialize the sampling kernels with the caller's transport operations.
//! Both shifts use the same queue storage. Barriers cover partial groups.
use super::{
    super::{Sequence, shader},
    program::configured_kernel,
};
use crate::{NativeError, ShaderPipeline};

const ATOMIC: &str = "
#ifdef __METAL_VERSION__
#define TI_RESET atomic_store_explicit(&counter,0u,memory_order_relaxed)
#define TI_RESERVE(i) i=atomic_fetch_add_explicit(&counter,1u,memory_order_relaxed)
#define TI_WIDTH atomic_load_explicit(&counter,memory_order_relaxed)
#else
#define TI_RESET counter=0u
#define TI_RESERVE(i) InterlockedAdd(counter,1u,i)
#define TI_WIDTH counter
#endif
";

fn compact(forward: bool, temporal: bool) -> String {
    let back = forward && temporal;
    include_str!("../../../../shaders/sampling/restir/compact.hlsli")
        .replace("TI_FROM", if forward { "x" } else { "y" })
        .replace("TI_TO", if forward { "q" } else { "p" })
        .replace("TI_MAP", if back { "previous" } else { "receivers" })
        .replace("TI_BACK", if back { "1u" } else { "0u" })
        .replace("TI_SHIFT", if forward { "a" } else { "b" })
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum DrawBudget {
    Fixed,
    Image,
    Feedback,
}

#[derive(Clone, Copy)]
pub(super) enum Operation {
    Generate(DrawBudget),
    History(bool),
    Neighbor(bool),
}
impl Operation {
    pub fn build(
        self,
        size: [u32; 2],
        callbacks: &str,
        compact_jobs: bool,
        descriptors: super::super::scene::Layout,
        geometry_segments: u8,
    ) -> Result<ShaderPipeline, NativeError> {
        let mut inputs = vec!["receivers"];
        let (stage, extra, budget) = match self {
            Self::Generate(budget) => {
                if descriptors.meshes == 0 {
                    inputs.push("bank");
                }
                match budget {
                    DrawBudget::Image => inputs.push("allocation"),
                    DrawBudget::Feedback => inputs.extend([
                        "feedback_config",
                        "raw_data",
                        "past",
                        "sampled",
                        "moments",
                        "feedback_out",
                    ]),
                    DrawBudget::Fixed => {}
                }
                (1, false, budget)
            }
            Self::History(dup) => {
                inputs.extend(["src", "previous", "old_src"]);
                if dup {
                    inputs.push("dup_map");
                }
                (2, dup, DrawBudget::Fixed)
            }
            Self::Neighbor(paired) => {
                inputs.push("src");
                if paired {
                    inputs.push("deltas");
                }
                (3, paired, DrawBudget::Fixed)
            }
        };
        let compact_jobs = compact_jobs && geometry_segments != 1;
        let common = format!(
            "#define TI_GEOMETRY_POOL {geometry_segments}\n#define TI_COMPACT {}\n#define TI_SPARSE 1\n#define TI_STAGE {stage}\n#define TI_EXTRA {}\n#define TI_ALLOCATED {}\n",
            u8::from(compact_jobs),
            u8::from(extra),
            u8::from(budget == DrawBudget::Image)
        );
        let scene = if descriptors.meshes > 0 {
            inputs.extend(super::super::scene::INPUTS);
            if descriptors.masks > 0 {
                inputs.push("opacity_maps");
            }
            super::super::scene::QUERY
        } else {
            ""
        };
        let prelude = [
            common.as_str(),
            &Sequence::Pcg.shader_library(),
            shader::HISTORY,
            shader::REUSE,
            shader::GRIS,
            shader::IMPORTANCE,
            include_str!("../../../../shaders/sampling/restir/records.hlsli"),
            include_str!("../../../../shaders/sampling/restir/resample.hlsli"),
            include_str!("../../../../shaders/sampling/restir/live.hlsli"),
            scene,
            if budget == DrawBudget::Feedback {
                include_str!("../../../../shaders/sampling/scene/feedback.hlsli")
            } else {
                ""
            },
            callbacks,
            ATOMIC,
        ]
        .join("\n");
        if stage == 1 {
            configured_kernel(
                size,
                &inputs,
                &prelude,
                "",
                include_str!("../../../../shaders/sampling/restir/generate.hlsli"),
                descriptors,
                geometry_segments != 0,
            )
        } else {
            let body = include_str!("../../../../shaders/sampling/restir/exchange.hlsli")
                .replace("// TI_FORWARD", &compact(true, stage == 2))
                .replace("// TI_REVERSE_SHIFT", &compact(false, stage == 2));
            let groups = if compact_jobs {
                "counter\nuint4 jobs[64];\nfloat4 states[64];\nuint success[64];"
            } else {
                ""
            };
            configured_kernel(
                size,
                &inputs,
                &prelude,
                groups,
                &body,
                descriptors,
                geometry_segments != 0,
            )
        }
    }
}
