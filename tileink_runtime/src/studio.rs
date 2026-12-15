use crate::{
    asset::SharedModel,
    camera::Orbit,
    editor::{History, Origin, Scene},
    gpu::Gpu,
};
pub use bevy_tileink::{Filter, LightingMode, RayPreset, ReconstructionSupport, Settings};
use glam::{Mat4, Vec3};
use tileink::scene3d::Msaa;
use tileink::{NativeContext, NativeError, NativeTexture};
pub struct Studio {
    pub model: SharedModel,
    pub environment_map: Option<std::rc::Rc<tileink::scene3d::pbr::EnvironmentMap>>,
    pub lights: Vec<tileink::scene3d::pbr::Light>,
    pub settings: Settings,
    pub camera: Orbit,
    pub game_view: crate::views::GameView,
    pub(crate) preview: Option<Gpu>,
    pub selected: usize,
    pub variant: Option<usize>,
    pub color_set: usize,
    pub scene: Scene,
    pub(crate) defaults: Vec<crate::editor::Factors>,
    pub(crate) history: History,
    pub(crate) document_at: std::time::Instant,
    pub path: Option<std::path::PathBuf>,
    pub(crate) source: Origin,
    pub(crate) panorama: Option<std::path::PathBuf>,
    pub stats: String,
    pub size: [u32; 2],
    pub(crate) bounds: (Vec3, f32),
    pub(crate) bounds_world: Vec<Mat4>,
    floor: f32,
    pub(crate) gpu: Option<Gpu>,
    /// Interactive hosts must wake the viewport after compilation completes.
    pub progressive_materials: bool,
    pub(crate) prefabs: Vec<crate::editor::Link>,
    pub(crate) imports: Vec<crate::editor::Mount>,
}
impl Default for Studio {
    fn default() -> Self {
        let mut s = Self {
            source: Origin::Builtin,
            ..Self::new(bevy_tileink::sample())
        };
        let root = s.scene.entity(0);
        s.scene
            .app
            .world_mut()
            .entity_mut(root)
            .insert(crate::game::Spin::default());
        s
    }
}
impl Studio {
    pub fn reconstruction_support(&self) -> Option<ReconstructionSupport> {
        self.gpu
            .as_ref()
            .map(|g| ReconstructionSupport::query(&g.ctx))
    }
    pub fn supports_ray_queries(&self) -> Option<bool> {
        self.gpu.as_ref().map(|g| g.ctx.supports_ray_queries())
    }
    pub fn next_filter(&mut self) {
        self.settings.filter = self.successor(self.settings.filter);
    }
    pub fn successor(&self, current: Filter) -> Filter {
        let Some(start) = Filter::ALL.iter().position(|&m| m == current) else {
            return Filter::Off;
        };
        Filter::ALL
            .iter()
            .copied()
            .cycle()
            .skip(start + 1)
            .find(|m| {
                if !m.available(self.reconstruction_support().unwrap_or_default()) {
                    return false;
                }
                m.coverage() == Msaa::Off
                    || self
                        .gpu
                        .as_ref()
                        .is_some_and(|g| g.ctx.supports_msaa(m.coverage()))
            })
            .unwrap()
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
        if let Some(gpu) = &mut self.preview {
            gpu.reset_history();
        }
        if let Some(gpu) = &mut self.gpu {
            gpu.reset_history();
        }
    }
    /// Stage GPU assets on the current device before replacing the live scene.
    pub fn replace_scene(&mut self, mut next: Self) -> Result<(), NativeError> {
        // A worker can finish reading before the Save prompt or Ctrl+S.
        // Never install that older revision over the just-saved document.
        if self.path.is_some() && next.path == self.path && next.document_at < self.document_at {
            return Ok(());
        }
        if let Some(gpu) = &self.gpu {
            next.gpu = Some(Gpu::new(&gpu.ctx, &next.model)?);
        }
        *self = next;
        Ok(())
    }
    pub fn new(model: impl Into<SharedModel>) -> Self {
        Self::with_catalog(model, crate::editor::Components::editor())
    }
    pub fn with_catalog(model: impl Into<SharedModel>, catalog: crate::editor::Components) -> Self {
        let model = model.into();
        let scene = Scene::with_catalog(&model, catalog);
        let bounds_world = model.world(&[]);
        let bounds = model
            .bounds(&bounds_world, None)
            .unwrap_or((Vec3::ZERO, 1.));
        let selected = model
            .nodes
            .iter()
            .position(|n| !n.primitives.is_empty())
            .unwrap_or(0);
        Self {
            defaults: model
                .materials
                .iter()
                .map(crate::editor::Factors::from)
                .collect(),
            model,
            environment_map: None,
            lights: Vec::new(),
            camera: Orbit::fit(bounds, 1.),
            game_view: Default::default(),
            preview: None,
            settings: Settings::default(),
            selected,
            variant: None,
            color_set: 0,
            scene,
            history: History::default(),
            document_at: std::time::Instant::now(),
            path: None,
            source: Origin::Runtime,
            panorama: None,
            stats: String::new(),
            size: [0; 2],
            bounds,
            bounds_world: Vec::new(),
            floor: 0.,
            gpu: None,
            progressive_materials: false,
            prefabs: vec![],
            imports: Vec::new(),
        }
    }
    pub fn world(&self) -> Vec<Mat4> {
        self.scene.matrices()
    }
    // Refit lighting only when model transforms change. Camera navigation
    // and selecting a subtree must leave the full shadow volume intact.
    pub(crate) fn update_bounds(&mut self, world: &[Mat4]) {
        if world != self.bounds_world
            && let Some((bounds, floor)) = self.scene_bounds(world, None)
        {
            self.bounds = bounds;
            self.floor = floor;
            self.bounds_world = world.to_vec();
        }
    }
    pub fn grid_floor(&self) -> f32 {
        self.floor
    }
    pub fn prepare_view(&mut self, size: [u32; 2]) {
        if self.size.contains(&0) {
            self.size = size;
            self.focus(false);
        } else {
            self.scene.update();
        }
    }
    pub fn focus(&mut self, selected: bool) {
        self.scene.update();
        let world = self.world();
        self.update_bounds(&world);
        let focus = if selected {
            self.scene_bounds(&world, Some(self.selected)).map(|b| b.0)
        } else {
            Some(self.bounds)
        };
        if let Some(bounds) = focus {
            self.camera = Orbit::fit(
                bounds,
                self.size[0].max(1) as f32 / self.size[1].max(1) as f32,
            );
        }
    }
    pub fn material(&self) -> Option<usize> {
        self.model.nodes[self.scene.object(self.selected).source]
            .primitives
            .clone()
            .next()
            .map(|p| {
                self.scene
                    .material_override(self.selected)
                    .unwrap_or_else(|| self.model.primitives[p].selected(self.variant))
            })
    }
    /// Material factors are asset edits. Count all referencing entities,
    /// including hidden instances and non-first primitives.
    pub fn material_users(&self, material: usize) -> usize {
        (0..self.scene.len())
            .filter(|&i| {
                if let Some(m) = self.scene.material_override(i) {
                    return m == material;
                }
                self.model.nodes[self.scene.object(i).source]
                    .primitives
                    .clone()
                    .any(|j| self.model.primitives[j].selected(self.variant) == material)
            })
            .count()
    }
    pub fn effective_visibility(&self) -> Vec<bool> {
        self.scene.visibility()
    }
    /// One Studio belongs to one window device. A resize replaces sized
    /// attachments but keeps the uploaded asset and already submitted frames.
    pub fn render(
        &mut self,
        ctx: &NativeContext,
        size: [u32; 2],
    ) -> Result<NativeTexture, NativeError> {
        self.prepare_view(size);
        self.size = size;
        let mut gpu = match self.gpu.take() {
            Some(g) if ctx.shares_device(&g.ctx) => g,
            _ => Gpu::new(ctx, &self.model)?,
        };
        let frame = self.scene.world().resource::<bevy_tileink::RenderFrame>();
        let bounds = gpu.bounds(frame).unwrap_or(self.bounds);
        gpu.progressive_materials(self.progressive_materials);
        let result = gpu.draw(
            bevy_tileink::gpu::View {
                model: &self.model,
                frame,
                camera: self.camera,
                settings: self.settings,
                bounds,
                color_set: self.color_set,
                variant: self.variant,
                lights: &self.lights,
                environment_map: self.environment_map.as_ref(),
            },
            size,
        );
        self.stats.clone_from(&gpu.stats);
        self.gpu = Some(gpu);
        result
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stale_open_does_not_replace_a_newer_save() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("demo.tkscene");
        let mut s = Studio::default();
        s.save_scene(&path).unwrap();
        let old = crate::editor::Loaded::open(&path).unwrap();
        s.edit(None, |s| s.scene.rename(0, "Saved after reading"));
        s.save_scene(&path).unwrap();
        s.replace_scene(old.activate()).unwrap();
        assert_eq!(s.scene.name(0), "Saved after reading");
        let mut fresh = crate::editor::Loaded::open(&path).unwrap().activate();
        fresh.scene.rename(0, "Reloaded");
        s.replace_scene(fresh).unwrap();
        assert_eq!(s.scene.name(0), "Reloaded");
    }
    #[test]
    fn lighting_bounds_follow_model_edits_independently_of_camera() {
        let mut s = Studio::default();
        let before = s.bounds;
        for i in 0..s.scene.len() {
            if s.scene.parent(i).is_none() {
                let mut pose = s.scene.pose(i);
                pose.scale *= 2.;
                pose.translation += Vec3::X;
                s.scene.set_pose(i, pose);
            }
        }
        s.focus(true);
        assert!((s.bounds.1 - before.1 * 2.).abs() < 1e-4);
        assert_eq!(Some(s.bounds), s.model.bounds(&s.world(), None));
    }
}
