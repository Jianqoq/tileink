//! Per-view NGX sizing. Query once per display size and quality change, never
//! apply an approximate scale to an unsupported device or diagnostic view.
use super::{NativeContext, Renderer3D, pbr::trace::gpu::hybrid::Hybrid};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u32)]
pub enum SuperResolution {
    #[default]
    Off,
    Quality,
    Balanced,
    Performance,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Plan {
    pub input: [u32; 2],
    pub output: [u32; 2],
    pub mode: SuperResolution,
}
impl Plan {
    pub const fn native(output: [u32; 2]) -> Self {
        Self {
            input: output,
            output,
            mode: SuperResolution::Off,
        }
    }
    fn choose(output: [u32; 2], mode: SuperResolution, input: Option<[u32; 2]>) -> Self {
        if mode != SuperResolution::Off
            && let Some(input) = input
            && input.iter().zip(output).all(|(&a, b)| a > 0 && a < b)
        {
            return Self {
                input,
                output,
                mode,
            };
        }
        Self::native(output)
    }
    pub fn scaled(self) -> bool {
        self.input != self.output
    }
    pub fn output_pixels(self) -> u64 {
        u64::from(self.output[0]) * u64::from(self.output[1])
    }
}

#[derive(Default)]
pub(super) struct Resolution {
    mode: SuperResolution,
    cached: Option<Plan>,
    pub index: u32,
}
impl Resolution {
    pub fn plan(&mut self, ctx: &NativeContext, output: [u32; 2], lit: bool) -> Plan {
        if !lit || self.mode == SuperResolution::Off || output.contains(&0) {
            return Plan::native(output);
        }
        if let Some(p) = self.cached
            && p.output == output
        {
            return p;
        }
        let plan = Plan::choose(output, self.mode, ctx.dlss_input(output, self.mode as u32));
        self.index = 0;
        self.cached = Some(plan);
        plan
    }
}
impl Renderer3D {
    /// Request DLSS for lit PBR views. Successful scaling replaces spatial
    /// supersampling and post AA. A requested RR mode performs both jobs in one pass.
    pub fn set_super_resolution(&mut self, mode: SuperResolution) {
        if self.resolution.mode != mode {
            self.resolution = Resolution {
                mode,
                cached: None,
                index: 0,
            };
            self.reset_history();
        }
    }
    /// Internal shading size. Only one temporal resolver can own a view.
    pub(super) fn tsr_input(&self, size: [u32; 2]) -> [u32; 2] {
        if self.post.mode() == super::AntiAliasing::Tsr2
            && self.debug == super::DebugView::Lit
            && !self.spatial.active()
            && !self.rays.as_ref().is_some_and(Hybrid::wants_rr)
        {
            size.map(|v| v.div_ceil(2))
        } else {
            size
        }
    }
    /// Active internal dimensions, including viewport-local temporal scaling.
    pub fn render_resolution(&mut self, output: [u32; 2]) -> [u32; 2] {
        let plan = self
            .resolution
            .plan(&self.context, output, self.debug == super::DebugView::Lit);
        if plan.scaled() {
            plan.input
        } else {
            self.tsr_input(output)
        }
    }
}
#[test]
fn rejects_invalid_optimal_settings_without_scaling_ui() {
    let out = [1919, 1079];
    for bad in [None, Some([1, 0]), Some([1920, 600]), Some(out)] {
        assert!(!Plan::choose(out, SuperResolution::Quality, bad).scaled());
    }
    let input = Some([1280, 720]);
    assert!(Plan::choose(out, SuperResolution::Balanced, input).scaled());
    assert!(!Plan::choose(out, SuperResolution::Off, input).scaled());
}
