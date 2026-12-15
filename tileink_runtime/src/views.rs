//! Scene is an authoring camera. Game uses a separately serialized camera
//! (or an automatic fit), scale and AA. Preview never runs Startup or Update.
use crate::{
    camera::Orbit,
    gpu::{Gpu, View},
    studio::{Filter, Settings, Studio},
};
use anyhow::ensure;
use tileink::{NativeContext, NativeError, NativeTexture};

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct GameView {
    pub camera: Option<Orbit>,
    pub scale: f32,
    pub filter: Filter,
    #[serde(default, with = "bevy_tileink::settings::SavedResolution")]
    pub upscale: bevy_tileink::SuperResolution,
    #[serde(default)]
    pub sampling: bevy_tileink::settings::Sampling,
    #[serde(default, with = "bevy_tileink::settings::SavedEffects")]
    pub effects: tileink::scene3d::pbr::Effects,
}
impl Default for GameView {
    fn default() -> Self {
        let s = Settings::default();
        Self {
            camera: None,
            scale: s.scale,
            filter: s.filter,
            upscale: s.upscale,
            sampling: s.sampling,
            effects: s.effects,
        }
    }
}
impl GameView {
    pub(crate) fn validate(&self) -> anyhow::Result<()> {
        ensure!((0.5..=1.5).contains(&self.scale), "invalid game resolution");
        ensure!(self.effects.valid(), "invalid game effects");
        ensure!(self.sampling.valid(), "invalid Game sampling settings");
        if let Some(camera) = self.camera {
            ensure!(
                camera.center.is_finite()
                    && camera.yaw.is_finite()
                    && (-1.56..=1.56).contains(&camera.pitch)
                    && camera.radius.is_finite()
                    && camera.radius > 0.
                    && camera.distance.is_finite()
                    && camera.distance > 0.
                    && camera.view(glam::Vec3::Y).camera.is_finite(),
                "invalid game camera"
            );
        }
        Ok(())
    }
}
impl Studio {
    pub fn profile(&self, game: bool) -> Option<&crate::gpu::FrameProfile> {
        self.profiles(game)?.back()
    }
    pub fn profiles(
        &self,
        game: bool,
    ) -> Option<&std::collections::VecDeque<crate::gpu::FrameProfile>> {
        Some(if game {
            self.preview.as_ref()?.profiles()
        } else {
            self.gpu.as_ref()?.profiles()
        })
    }
    pub fn prewarm_graph(&self) -> Result<(), NativeError> {
        if let Some(gpu) = &self.gpu {
            let blend = self.model.materials.iter().any(|m| m.blend);
            gpu.prewarm_graph(self.settings, blend)?;
            if let Some(preview) = &self.preview {
                preview.prewarm_graph(self.game_settings(), blend)?;
            }
        }
        Ok(())
    }
    pub fn material_pending(&self, game: bool) -> bool {
        (if game { &self.preview } else { &self.gpu })
            .as_ref()
            .is_some_and(|g| g.material_pending())
    }
    pub fn game_camera(&self) -> Orbit {
        self.game_view
            .camera
            .unwrap_or_else(|| Orbit::fit(self.bounds, 1.))
    }
    pub fn game_settings(&self) -> Settings {
        Settings {
            filter: self.game_view.filter,
            upscale: self.game_view.upscale,
            sampling: self.game_view.sampling,
            effects: self.game_view.effects,
            scale: self.game_view.scale,
            debug: Settings::default().debug,
            ..self.settings
        }
    }
    pub fn close_preview(&mut self) {
        self.preview = None;
    }
    pub fn preview(
        &mut self,
        ctx: &NativeContext,
        size: [u32; 2],
    ) -> Result<(NativeTexture, String), NativeError> {
        self.scene.update();
        let frame = self.scene.world().resource::<bevy_tileink::RenderFrame>();
        let camera = self.game_view.camera;
        let settings = self.game_settings();
        if self.gpu.as_ref().is_none_or(|g| !ctx.shares_device(&g.ctx)) {
            self.gpu = Some(Gpu::new(ctx, &self.model)?);
        }
        let primary = self.gpu.as_ref().unwrap();
        let gpu = self.preview.get_or_insert_with(|| primary.fork_view());
        gpu.sync_view(primary);
        gpu.progressive_materials(self.progressive_materials);
        let bounds = gpu.bounds(frame).unwrap_or(self.bounds);
        let camera =
            camera.unwrap_or_else(|| Orbit::fit(bounds, size[0] as f32 / size[1].max(1) as f32));
        let image = gpu.draw_camera(
            View {
                model: &self.model,
                frame,
                camera,
                settings,
                bounds,
                color_set: self.color_set,
                variant: self.variant,
                lights: &self.lights,
                environment_map: self.environment_map.as_ref(),
            },
            size,
            frame.native_camera,
        )?;
        Ok((image, gpu.stats.clone()))
    }
}
// A thumbnail is an independent retained viewport. It shares immutable
// geometry and the compressed atlas, never the editor's target or reconstruction history.
impl Studio {
    pub fn thumbnail(
        &mut self,
        ctx: &NativeContext,
        asset: usize,
        pixels: u32,
        cache: &mut Option<Gpu>,
    ) -> Result<NativeTexture, NativeError> {
        if asset >= self.asset_count() {
            return Err(NativeError::Recording("retired asset".into()));
        }
        if self.gpu.as_ref().is_none_or(|g| !ctx.shares_device(&g.ctx)) {
            self.gpu = Some(Gpu::new(ctx, &self.model)?);
        }
        let primary = self.gpu.as_ref().unwrap();
        if cache.as_ref().is_none_or(|g| !ctx.shares_device(&g.ctx)) {
            *cache = Some(primary.fork_view());
        }
        let gpu = cache.as_mut().unwrap();
        gpu.sync_view(primary);
        gpu.progressive_materials(self.progressive_materials);
        let mut frame = bevy_tileink::RenderFrame::default();
        let range = self.asset_nodes(asset);
        let mut poses = Vec::with_capacity(range.len());
        for id in range.clone() {
            let n = &self.model.nodes[id];
            let matrix = n
                .parent
                .filter(|p| range.contains(p))
                .map_or(glam::Mat4::IDENTITY, |p| poses[p - range.start])
                * n.local;
            poses.push(matrix);
            if !n.primitives.is_empty() {
                let key = (id + 1) as u32;
                frame.instances.push(bevy_tileink::Instance {
                    segment: None,
                    motion_key: key,
                    id: key,
                    source: id,
                    world: matrix,
                    visible: true,
                    material: None,
                });
            }
        }
        let bounds = gpu.bounds(&frame).unwrap_or(self.bounds);
        let settings = Settings {
            filter: Filter::Off,
            ray_shadows: false,
            contact: 0.,
            ..Default::default()
        };
        gpu.draw(
            View {
                model: &self.model,
                frame: &frame,
                camera: Orbit::fit(bounds, 1.),
                settings,
                bounds,
                variant: self.variant,
                color_set: self.color_set,
                lights: &[],
                environment_map: None,
            },
            [pixels, pixels],
        )
    }
}
