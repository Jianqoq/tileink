//! Device-local game renderer reused by embedded and standalone surfaces.
use crate::{
    Environment, RenderFrame, WindowScene,
    asset::SharedModel,
    camera::Orbit,
    gpu::{Gpu, View},
};
use bevy_asset::{AssetId, Assets};
use bevy_ecs::{change_detection::Tick, prelude::*};
use tileink::{Canvas, NativeContext, NativeError, NativeTexture};
#[derive(Resource)]
pub struct Overlay(pub fn(&mut Canvas, [u32; 2]));

pub struct GameInput<'a> {
    pub(crate) model: &'a SharedModel,
    pub(crate) revision: Tick,
    pub(crate) frame: &'a RenderFrame,
    pub(crate) config: &'a WindowScene,
    pub(crate) environment: Option<&'a Environment>,
}
impl<'a> GameInput<'a> {
    pub fn from_world(world: &'a World) -> Option<Self> {
        let config = world.get_resource::<WindowScene>()?;
        let assets = world.get_resource_ref::<Assets<SharedModel>>()?;
        let revision = assets.last_changed();
        Some(Self {
            model: assets.into_inner().get(&config.model)?,
            revision,
            frame: world.get_resource::<RenderFrame>()?,
            config,
            environment: world.get_non_send(),
        })
    }
}
/// Common lower layer. Size is the physical render extent including resolution scale.
#[derive(Default)]
pub struct GameRenderer {
    scene: Option<(AssetId<SharedModel>, Tick, Gpu)>,
}
impl GameRenderer {
    pub fn stats(&self) -> &str {
        self.scene.as_ref().map_or("", |(_, _, g)| &g.stats)
    }
    pub fn draw(
        &mut self,
        ctx: &NativeContext,
        size: [u32; 2],
        input: GameInput<'_>,
    ) -> Result<NativeTexture, NativeError> {
        let GameInput {
            model,
            revision,
            frame,
            config,
            environment,
        } = input;
        let id = config.model.id();
        // Compare against the actual upload, not the previous update: the
        // window might have been minimized through an asset replacement.
        if self.scene.as_ref().is_none_or(|(key, tick, g)| {
            *key != id || *tick != revision || !ctx.shares_device(&g.ctx)
        }) {
            self.scene = Some((id, revision, Gpu::new(ctx, model)?));
        }
        let (_, _, gpu) = self.scene.as_mut().unwrap();
        let bounds = gpu.bounds(frame).unwrap_or((glam::Vec3::ZERO, 1.));
        let camera = frame
            .camera
            .unwrap_or_else(|| Orbit::fit(bounds, size[0] as f32 / size[1] as f32));
        gpu.draw(
            View {
                model,
                frame,
                camera,
                bounds,
                environment_map: environment.map(|e| &e.0),
                settings: config.settings,
                variant: config.variant,
                color_set: config.color_set,
                lights: &config.lights,
            },
            size,
        )
    }
}
/// Same opaque backdrop for the embedded viewport and the primary game window.
pub fn backdrop(canvas: &mut Canvas, width: f64, height: f64) {
    use peniko::{Color, Gradient, kurbo::Rect};
    let grad = Gradient::new_linear((0., 0.), (0., height)).with_stops([
        Color::from_rgb8(36, 41, 50),
        Color::from_rgb8(57, 64, 74),
        Color::from_rgb8(38, 43, 51),
    ]);
    canvas.push_rect(
        Rect::new(0., 0., width, height),
        tileink::Radius::ZERO,
        &grad,
    );
}
