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
}
impl Default for GameView {
    fn default() -> Self {
        let s = Settings::default();
        Self {
            camera: None,
            scale: s.scale,
            filter: s.filter,
        }
    }
}
impl GameView {
    pub(crate) fn validate(&self) -> anyhow::Result<()> {
        ensure!((0.5..=1.5).contains(&self.scale), "invalid game resolution");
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
    pub fn game_camera(&self) -> Orbit {
        self.game_view
            .camera
            .unwrap_or_else(|| Orbit::fit(self.bounds, 1.))
    }
    pub fn game_settings(&self) -> Settings {
        Settings {
            filter: self.game_view.filter,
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
        let camera = self.game_camera();
        let settings = self.game_settings();
        if self
            .preview
            .as_ref()
            .is_none_or(|gpu| !ctx.shares_device(&gpu.ctx))
        {
            self.preview = Some(Gpu::new(ctx, &self.model)?);
        }
        let gpu = self.preview.as_mut().unwrap();
        let bounds = gpu.bounds(frame).unwrap_or(self.bounds);
        let image = gpu.draw(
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
        )?;
        Ok((image, gpu.stats.clone()))
    }
}
