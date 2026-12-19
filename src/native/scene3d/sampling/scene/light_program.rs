//! Only specialize on layout, path domain, and resources read by a pass.
//! Frame numbers and tuning thresholds stay in GPU parameters.
use super::super::{
    Sequence, Sequences, resident,
    restir::{Enhancements, program::lighting_kernel},
};
use super::light_reuse::BankUse;
use super::{Layout, LightReuse, LightSelection, PrefixProposal, QUERY, Result};
use crate::ShaderPipeline;

#[derive(PartialEq, Eq)]
enum Passes {
    Independent,
    Direct {
        adaptive: bool,
    },
    Enhanced {
        spatial: bool,
        paired: bool,
        compact: bool,
    },
}
#[derive(PartialEq, Eq)]
struct Key {
    usage: BankUse,
    routes: u32,
    grid: bool,
    passes: Passes,
    segments: u32,
    prefix: u32,

    atlas: u32,
}
#[derive(Default)]
pub(super) struct Programs {
    pub usage: BankUse,
    cached: Option<(Layout, Key, Vec<ShaderPipeline>)>,
}

impl Programs {
    pub fn prepare(
        &mut self,
        size: [u32; 2],
        layout: Layout,
        routes: Sequences,
        selection: LightSelection,
        mode: LightReuse,
        atlas: u32,
    ) -> Result<&[ShaderPipeline]> {
        let grid = u32::from(selection != LightSelection::LightBvh);
        let reuse = matches!(mode, LightReuse::Restir(_));
        let adaptive = matches!(mode,LightReuse::Restir(s) if matches!(s.budget,super::CandidateBudget::Adaptive{..}));
        let (options, spatial) = match mode {
            LightReuse::Restir(s) => (s.options(), s.options().is_some() && s.neighbors > 0),
            LightReuse::Independent => (None, false),
        };
        let paired =
            spatial && options.is_some_and(|p| p.enhancements.contains(Enhancements::PAIRS));
        let compact = options.is_some_and(|p| p.enhancements.contains(Enhancements::FORCE_NEE));
        let prefix = options.map_or(0, |o| match o.prefix {
            PrefixProposal::Reconnect => 1,
            PrefixProposal::Material(_) => 3,
            PrefixProposal::Surface if o.needs_materials() => 4,
            PrefixProposal::Surface | PrefixProposal::Hemisphere => 2,
        });
        let segments = options.map_or(1, |o| o.max_bounces + 1);
        let public = u32::from(self.usage == BankUse::Public);
        let replay_row = if self.usage == BankUse::Public { 4 } else { 3 };
        let mask = Key {
            usage: self.usage,
            routes: routes.algorithm_mask(),
            grid: grid != 0,
            passes: if options.is_some() {
                Passes::Enhanced {
                    spatial,
                    paired,
                    compact,
                }
            } else if reuse {
                Passes::Direct { adaptive }
            } else {
                Passes::Independent
            },
            segments,
            prefix,

            atlas,
        };
        if !self
            .cached
            .as_ref()
            .is_some_and(|(l, m, _)| l.supports(layout) && *m == mask)
        {
            let enhanced = options.is_some();
            let strategy = if enhanced { 3 } else { 0 };
            let packed = u32::from(compact);
            let dynamic = u32::from(enhanced || adaptive);
            let mut inputs = vec!["receivers", "emitters", "light_tree", "sky"];
            if grid != 0 {
                inputs.push("light_cells");
            }
            if routes.uses(Sequence::Stbn) {
                inputs.push("ti_mask");
            }
            if reuse {
                inputs.push("donors");
                if dynamic != 0 {
                    inputs.push("raw_data");
                }
                if atlas > 0 {
                    inputs.push("surface_inputs");
                }
            }
            if enhanced {
                inputs.extend(["feedback_out", "secondary_motion"]);
            }
            layout.append_inputs(&mut inputs, prefix == 4);
            let mut programs = Vec::new();
            let stages: &[u32] = if spatial {
                &[1, 3]
            } else if enhanced {
                &[1]
            } else if reuse {
                &[1, 2]
            } else {
                &[0]
            };
            for &stage in stages {
                let extra = u32::from(paired);
                let extension = if enhanced {
                    concat!(
                        include_str!("../../../../shaders/sampling/scene/light_neighbor.hlsli"),
                        include_str!("../../../../shaders/sampling/scene/light_enhanced.hlsli")
                    )
                } else {
                    ""
                };
                let surface = if prefix == 4 {
                    super::material::PATH_SURFACE
                } else {
                    ""
                };
                let address = super::light_tree::ADDRESS;
                let header = resident::routed_prelude(
                    routes,
                    &format!(
                        "#define TI_PUBLIC_BANK {public}\n#define TI_REPLAY_ROW {replay_row}u\n#define TI_STAGE {stage}\n#define TI_EXTRA {extra}\n#define TI_LIGHT_GRID {grid}\n#define TI_REUSE_STAGE {stage}\n#define TI_LIGHT_STRATEGY {strategy}\n#define TI_LIGHT_SEGMENTS {segments}\n#define TI_PREFIX {prefix}\n#define TI_ATLAS {atlas}\n#define TI_COMPACT {packed}\n#define TI_DYNAMIC {dynamic}\n{QUERY}\n{surface}\n{address}\n{}\n{}\n{}\n{}\n{extension}",
                        concat!(
                            include_str!("../../../../shaders/sampling/scene/env_draw.hlsli"),
                            include_str!("../../../../shaders/sampling/scene/light_segment.hlsli")
                        ),
                        include_str!("../../../../shaders/sampling/scene/light_bvh.hlsli"),
                        include_str!("../../../../shaders/sampling/scene/light_candidate.hlsli"),
                        if reuse {
                            concat!(
                                include_str!("../../../../shaders/sampling/reuse.hlsli"),
                                include_str!("../../../../shaders/sampling/restir/connect.hlsli"),
                                include_str!("../../../../shaders/sampling/scene/light_mis.hlsli"),
                                include_str!("../../../../shaders/sampling/scene/media.hlsli"),
                                include_str!("../../../../shaders/sampling/scene/bsdf.hlsli"),
                                include_str!(
                                    "../../../../shaders/sampling/scene/light_scatter.hlsli"
                                ),
                                include_str!("../../../../shaders/sampling/scene/light_bank.hlsli"),
                                include_str!("../../../../shaders/sampling/scene/light_walk.hlsli"),
                                include_str!("../../../../shaders/sampling/scene/light_di.hlsli")
                            )
                        } else {
                            ""
                        }
                    ),
                );
                let body = if enhanced {
                    include_str!("../../../../shaders/sampling/scene/light_exchange.hlsli")
                } else {
                    include_str!("../../../../shaders/sampling/scene/light_draw.hlsli")
                };
                programs.push(lighting_kernel(size, &inputs, &header, "", body, layout)?);
            }
            self.cached = Some((layout, mask, programs));
        }
        self.cached
            .as_ref()
            .map(|(_, _, programs)| programs.as_slice())
            .ok_or_else(|| super::invalid("missing light programs"))
    }
}
