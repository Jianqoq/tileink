//! Cache the independent light draw for compatible resource layouts and sampling routes.
use super::super::{Sequence, Sequences, program::lighting_kernel, resident};
use super::{Layout, LightSelection, QUERY, Result};
use crate::ShaderPipeline;

#[derive(Default)]
pub(super) struct Programs {
    cached: Option<(Layout, u32, bool, ShaderPipeline)>,
}
impl Programs {
    pub fn prepare(
        &mut self,
        size: [u32; 2],
        layout: Layout,
        routes: Sequences,
        selection: LightSelection,
    ) -> Result<&ShaderPipeline> {
        let grid = selection != LightSelection::NeeAt;
        let mask = routes.algorithm_mask();
        if self
            .cached
            .as_ref()
            .is_none_or(|(l, m, g, _)| !l.supports(layout) || *m != mask || *g != grid)
        {
            let mut inputs = vec!["receivers", "emitters", "light_distribution", "sky"];
            if grid {
                inputs.push("light_cells");
            }
            if routes.uses(Sequence::Stbn) {
                inputs.push("ti_mask");
            }
            layout.append_inputs(&mut inputs, false);
            let address = super::light_distribution::ADDRESS;
            let header = resident::routed_prelude(
                routes,
                &format!(
                    "#define TI_LIGHT_GRID {}\n{QUERY}\n{address}\n{}\n{}\n{}\n{}\n{}",
                    u32::from(grid),
                    include_str!("../../../../shaders/sampling/scene/env_draw.hlsli"),
                    include_str!("../../../../shaders/sampling/scene/light_segment.hlsli"),
                    include_str!("../../../../shaders/sampling/scene/nee_global.hlsli"),
                    include_str!("../../../../shaders/sampling/scene/nee_select.hlsli"),
                    include_str!("../../../../shaders/sampling/scene/light_candidate.hlsli"),
                ),
            );
            let body = include_str!("../../../../shaders/sampling/scene/light_draw.hlsli");
            let program = lighting_kernel(size, &inputs, &header, "", body, layout)?;
            self.cached = Some((layout, mask, grid, program));
        }
        self.cached
            .as_ref()
            .map(|(_, _, _, p)| p)
            .ok_or_else(|| super::invalid("missing light program"))
    }
}
