use crate::{asset::Model, camera::Orbit, gpu::Gpu};
use glam::{Mat4, Vec3};
use tileink::scene3d::Msaa;
use tileink::{NativeContext, NativeError, NativeTexture, scene3d::DebugView};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Filter {
    Off,
    Fxaa,
    Smaa,
    Msaa2,
    Msaa4,
    Msaa8,
    Taa,
}
impl Filter {
    pub const ALL: [Self; 7] = [
        Self::Off,
        Self::Fxaa,
        Self::Smaa,
        Self::Msaa2,
        Self::Msaa4,
        Self::Msaa8,
        Self::Taa,
    ];
    pub fn coverage(self) -> Msaa {
        match self {
            Self::Msaa2 => Msaa::X2,
            Self::Msaa4 => Msaa::X4,
            Self::Msaa8 => Msaa::X8,
            _ => Msaa::Off,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Fxaa => "FXAA",
            Self::Smaa => "SMAA 1x · High",
            Self::Msaa2 => "MSAA 2x",
            Self::Msaa4 => "MSAA 4x",
            Self::Msaa8 => "MSAA 8x",
            Self::Taa => "TAA",
        }
    }
}

#[derive(Clone, Copy)]
pub struct Settings {
    pub filter: Filter,
    pub exposure: f32,
    pub environment: f32,
    pub direction: f32,
    pub intensity: f32,
    pub shadows: bool,
    pub scale: f32,
    pub debug: DebugView,
    pub lod: f32,
    pub contact: f32,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            filter: Filter::Fxaa,
            exposure: 1.0,
            environment: 0.75,
            direction: -0.65,
            intensity: 4.,
            shadows: true,
            scale: 1.,
            debug: DebugView::Lit,
            lod: 0.,
            contact: 0.08,
        }
    }
}
pub struct Studio {
    pub model: Model,
    pub settings: Settings,
    pub camera: Orbit,
    pub selected: usize,
    pub variant: Option<usize>,
    pub color_set: usize,
    pub visible: Vec<bool>,
    pub offsets: Vec<Vec3>,
    pub rotations: Vec<f32>,
    pub scales: Vec<f32>,
    pub stats: String,
    pub size: [u32; 2],
    pub(crate) bounds: (Vec3, f32),
    gpu: Option<Gpu>,
}
impl Default for Studio {
    fn default() -> Self {
        Self::new(crate::sample::sample())
    }
}
impl Studio {
    pub fn next_filter(&mut self) {
        let start = Filter::ALL
            .iter()
            .position(|&m| m == self.settings.filter)
            .unwrap();
        self.settings.filter = Filter::ALL
            .iter()
            .copied()
            .cycle()
            .skip(start + 1)
            .find(|m| {
                m.coverage() == Msaa::Off
                    || self
                        .gpu
                        .as_ref()
                        .is_some_and(|g| g.ctx.supports_msaa(m.coverage()))
            })
            .unwrap();
    }
    /// Wait for the most recently submitted frame, including all AA passes.
    /// Return the summed GPU intervals and active attachment bytes, including the output.
    pub fn finish_frame(&mut self) -> Result<(Option<f64>, u64), NativeError> {
        self.gpu
            .as_mut()
            .ok_or_else(|| {
                NativeError::Recording("render a frame before collecting statistics".into())
            })?
            .finish_frame()
    }
    pub fn reset_history(&mut self) {
        if let Some(gpu) = &mut self.gpu {
            gpu.reset_history();
        }
    }
    pub fn new(model: Model) -> Self {
        let n = model.nodes.len();
        let bounds = model
            .bounds(&model.world(&[]), None)
            .unwrap_or((Vec3::ZERO, 1.));
        let selected = model
            .nodes
            .iter()
            .position(|n| !n.primitives.is_empty())
            .unwrap_or(0);
        Self {
            model,
            camera: Orbit::fit(bounds, 1.),
            settings: Settings::default(),
            selected,
            variant: None,
            color_set: 0,
            visible: vec![true; n],
            offsets: vec![Vec3::ZERO; n],
            rotations: vec![0.; n],
            scales: vec![1.; n],
            stats: String::new(),
            size: [0; 2],
            bounds,
            gpu: None,
        }
    }
    pub fn world(&self) -> Vec<Mat4> {
        let edits: Vec<_> = self
            .offsets
            .iter()
            .enumerate()
            .map(|(i, &v)| {
                Mat4::from_translation(v)
                    * Mat4::from_rotation_y(self.rotations[i])
                    * Mat4::from_scale(Vec3::splat(self.scales[i]))
            })
            .collect();
        self.model.world(&edits)
    }
    pub fn focus(&mut self, selected: bool) {
        if let Some(bounds) = self
            .model
            .bounds(&self.world(), selected.then_some(self.selected))
        {
            self.camera = Orbit::fit(
                bounds,
                self.size[0].max(1) as f32 / self.size[1].max(1) as f32,
            );
        }
    }
    pub fn material(&self) -> Option<usize> {
        self.model.nodes[self.selected]
            .primitives
            .clone()
            .next()
            .map(|p| self.model.primitives[p].selected(self.variant))
    }
    pub fn effective_visibility(&self) -> Vec<bool> {
        let mut visible = self.visible.clone();
        for (i, n) in self.model.nodes.iter().enumerate() {
            if let Some(p) = n.parent {
                visible[i] = visible[i] && visible[p];
            }
        }
        visible
    }
    /// One Studio belongs to one window device. A resize replaces sized
    /// attachments but keeps the uploaded asset and already submitted frames.
    pub fn render(
        &mut self,
        ctx: &NativeContext,
        size: [u32; 2],
    ) -> Result<NativeTexture, NativeError> {
        if self.size.contains(&0) {
            self.size = size;
            self.focus(false);
        }
        self.size = size;
        let mut gpu = match self.gpu.take() {
            Some(g) if ctx.shares_device(&g.ctx) => g,
            _ => Gpu::new(ctx, &self.model)?,
        };
        let result = gpu.draw(self, size);
        self.gpu = Some(gpu);
        result
    }
}
