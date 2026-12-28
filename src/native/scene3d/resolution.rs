use super::{NativeContext, Renderer3D};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u32)]
pub enum SuperResolution {
    #[default]
    Off,
    Quality,
    Balanced,
    Performance,
    Dlaa,
    FsrNative,
    FsrQuality,
    FsrBalanced,
    FsrPerformance,
}

impl SuperResolution {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Quality => "DLSS Quality",
            Self::Balanced => "DLSS Balanced",
            Self::Performance => "DLSS Performance",
            Self::FsrQuality => "FSR Quality",
            Self::FsrBalanced => "FSR Balanced",
            Self::FsrPerformance => "FSR Performance",
            Self::Dlaa => "DLSS DLAA",
            Self::FsrNative => "FSR Native AA",
        }
    }
    #[must_use]
    pub const fn fsr(self) -> bool {
        matches!(
            self,
            Self::FsrNative | Self::FsrQuality | Self::FsrBalanced | Self::FsrPerformance
        )
    }
    pub(super) const fn ngx(self) -> u32 {
        match self {
            Self::Quality => 1,
            Self::Balanced => 2,
            Self::Performance => 3,
            _ => 0,
        }
    }
    fn fsr_size(self, output: [u32; 2]) -> [u32; 2] {
        let (num, den) = match self {
            Self::FsrQuality => (2, 3),
            Self::FsrBalanced => (10, 17),
            Self::FsrPerformance => (1, 2),
            _ => (1, 1),
        };
        output.map(|d| ((u64::from(d) * num / den) as u32).max(1))
    }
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
            && (if matches!(mode, SuperResolution::FsrNative | SuperResolution::Dlaa) {
                input == output && !input.contains(&0)
            } else {
                input.iter().zip(output).all(|(&a, b)| a > 0 && a < b)
            })
        {
            return Self {
                input,
                output,
                mode,
            };
        }
        Self::native(output)
    }
    pub fn active(self) -> bool {
        self.mode != SuperResolution::Off
    }
    pub fn output_pixels(self) -> u64 {
        u64::from(self.output[0]) * u64::from(self.output[1])
    }
}

#[derive(Default)]
pub(super) struct Resolution {
    mode: SuperResolution,
    cached: Option<Plan>,
    cached_ray: Option<Plan>,
    pub index: u32,
}
impl Resolution {
    pub(super) fn select(&mut self, mode: SuperResolution) -> bool {
        if self.mode == mode {
            return false;
        }
        *self = Self {
            mode,
            ..Default::default()
        };
        true
    }

    /// Only the built-in RR pass can change extent between transport and
    /// display. RAW, third-party same-size chains and unsupported requests
    /// keep native input. Raster and RR use distinct NGX bridge instances.
    pub(super) fn ray_plan(
        &mut self,
        ctx: &NativeContext,
        output: [u32; 2],
        builtin: bool,
    ) -> Plan {
        let mode = self.mode.ngx();
        if !builtin || mode == 0 || output.contains(&0) {
            return Plan::native(output);
        }
        if let Some(p) = self.cached_ray
            && p.output == output
        {
            return p;
        }
        let p = Plan::choose(output, self.mode, ctx.ray_dlss_input(output, mode));
        self.cached_ray = Some(p);
        p
    }

    pub fn plan(&mut self, ctx: &NativeContext, output: [u32; 2], lit: bool) -> Plan {
        if !lit || self.mode == SuperResolution::Off || output.contains(&0) {
            return Plan::native(output);
        }
        if let Some(p) = self.cached
            && p.output == output
        {
            return p;
        }
        let input = if self.mode.fsr() {
            ctx.supports_fsr().then(|| self.mode.fsr_size(output))
        } else if self.mode == SuperResolution::Dlaa {
            ctx.supports_dlaa().then_some(output)
        } else {
            ctx.dlss_input(output, self.mode.ngx())
        };
        let plan = Plan::choose(output, self.mode, input);
        self.index = 0;
        self.cached = Some(plan);
        plan
    }
}
impl Renderer3D {
    /// Request FSR or DLSS for lit PBR views. Reconstruction replaces spatial
    /// supersampling and post AA. With built-in path-traced RR, the three DLSS
    /// scaling modes change the tracing extent and reconstruct once. Off and
    /// DLAA both keep RR at native resolution. Submit the scene after changing
    /// modes, before sending any pose-only updates.
    pub fn set_super_resolution(&mut self, mode: SuperResolution) {
        if self.resolution.select(mode) {
            self.reset_history();
            if let Some(v) = &mut self.rays {
                v.invalidate_rr_extent();
            }
        }
    }
    pub(super) fn plan(&mut self, output: [u32; 2]) -> Plan {
        let allow = self.debug == super::DebugView::Color;
        self.resolution.plan(&self.context, output, allow)
    }
    pub fn render_resolution(&mut self, output: [u32; 2]) -> [u32; 2] {
        self.plan(output).input
    }
}
#[test]
fn native_aa_is_active_without_resizing() {
    let size = [1919, 1079];
    for mode in [SuperResolution::Dlaa, SuperResolution::FsrNative] {
        assert!(Plan::choose(size, mode, Some(size)).active());
        assert!(!Plan::choose(size, mode, None).active());
    }
    assert_eq!(SuperResolution::FsrBalanced.fsr_size(size), [1128, 634]);
    assert_eq!(SuperResolution::FsrPerformance.fsr_size([1, 1]), [1, 1]);
}
#[test]
fn rejects_invalid_optimal_settings_without_scaling_ui() {
    let out = [1919, 1079];
    for bad in [None, Some([1, 0]), Some([1920, 600]), Some(out)] {
        assert!(!Plan::choose(out, SuperResolution::Quality, bad).active());
    }
    let input = Some([1280, 720]);
    assert!(Plan::choose(out, SuperResolution::Balanced, input).active());
    assert!(!Plan::choose(out, SuperResolution::Off, input).active());
}
