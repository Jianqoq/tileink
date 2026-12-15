//! Device-local game renderer reused by embedded and standalone surfaces.
use crate::{
    RenderFrame, WindowScene,
    asset::SharedModel,
    camera::Orbit,
    gpu::{Gpu, View},
};
use bevy_asset::Assets;
use bevy_ecs::prelude::*;
use tileink::{Canvas, NativeContext, NativeError, NativeTexture};
#[derive(Resource)]
pub struct Overlay {
    pub background: fn(&mut Canvas, f64, f64),
    foreground: Box<Paint>,
}
type Paint = dyn Fn(&mut Canvas, [u32; 2]) + Send + Sync;
impl Overlay {
    /// A game can capture its HUD state without globals or a second render device.
    pub fn new(f: impl Fn(&mut Canvas, [u32; 2]) + Send + Sync + 'static) -> Self {
        Self {
            background: backdrop,
            foreground: Box::new(f),
        }
    }
    pub fn paint(&self, canvas: &mut Canvas, size: [u32; 2]) {
        (self.foreground)(canvas, size)
    }
}

pub struct GameInput<'a> {
    pub(crate) model: &'a SharedModel,
    pub(crate) frame: &'a RenderFrame,
    pub(crate) config: &'a WindowScene,
}
impl<'a> GameInput<'a> {
    pub fn from_world(world: &'a World) -> Option<Self> {
        let config = world.get_resource::<WindowScene>()?;
        let assets = world.get_resource::<Assets<SharedModel>>()?;
        Some(Self {
            model: world
                .get_resource::<RenderFrame>()?
                .native_model
                .as_ref()
                .or_else(|| assets.get(&config.model))?,
            frame: world.get_resource::<RenderFrame>()?,
            config,
        })
    }
}
/// Opt in to returning completed water contacts to gameplay. The
/// observer view never feeds the simulation.
#[derive(Resource, Default, Clone, Copy)]
pub struct WaterFeedback(pub Option<tileink::scene3d::pbr::WaterReadings>);
/// Common lower layer. Size is the physical render extent including resolution scale.
#[derive(Default)]
pub struct GameRenderer {
    camera: Option<tileink::scene3d::View>,
    scene: Option<(SharedModel, Gpu)>,
    observer: Option<Gpu>,
}
impl GameRenderer {
    pub fn water_feedback(&self) -> WaterFeedback {
        WaterFeedback(
            self.scene
                .as_ref()
                .and_then(|(_, gpu)| gpu.water_readings()),
        )
    }
    pub fn from_view(model: &SharedModel, gpu: &Gpu) -> Self {
        Self {
            scene: Some((model.clone(), gpu.fork_view())),
            observer: None,
            camera: None,
        }
    }
    pub fn profiles(
        &self,
        game: bool,
    ) -> Option<&std::collections::VecDeque<crate::gpu::FrameProfile>> {
        Some(if game {
            self.scene.as_ref()?.1.profiles()
        } else {
            self.observer.as_ref()?.profiles()
        })
    }
    pub fn observer_stats(&self) -> &str {
        self.observer.as_ref().map_or("", |g| &g.stats)
    }
    pub fn camera(&self) -> Option<tileink::scene3d::View> {
        self.camera
    }
    pub fn stats(&self) -> &str {
        self.scene.as_ref().map_or("", |(_, g)| &g.stats)
    }
    pub fn draw(
        &mut self,
        ctx: &NativeContext,
        size: [u32; 2],
        input: GameInput<'_>,
    ) -> Result<NativeTexture, NativeError> {
        self.draw_view(ctx, size, input, None)
    }
    /// A second renderer can inspect the same extracted world without changing
    /// the game's Orbit, output scale, AA settings or temporal history.
    pub fn draw_view(
        &mut self,
        ctx: &NativeContext,
        size: [u32; 2],
        input: GameInput<'_>,
        view: Option<(Orbit, crate::Settings)>,
    ) -> Result<NativeTexture, NativeError> {
        let GameInput {
            model,
            frame,
            config,
        } = input;
        // The retained Arc forces copy-on-write on mutation. Its identity
        // detects replacements even across minimized frames or same-tick edits.
        if let Some((previous, gpu)) = &mut self.scene
            && ctx.shares_device(&gpu.ctx)
        {
            if !std::ptr::eq(&**previous, &**model) {
                gpu.refresh(previous, model)?;
                *previous = model.clone();
            }
        } else {
            self.scene = Some((model.clone(), Gpu::new(ctx, model)?));
        }
        let (_, gpu) = self.scene.as_mut().unwrap();
        gpu.sync_segments(model, frame, config.color_set)?;
        let gpu = if view.is_some() {
            let observer = self.observer.get_or_insert_with(|| gpu.fork_view());
            observer.sync_observer(gpu);
            observer
        } else {
            gpu
        };
        let bounds = gpu.bounds(frame).unwrap_or((glam::Vec3::ZERO, 1.));
        let camera = frame
            .camera
            .unwrap_or_else(|| Orbit::fit(bounds, size[0] as f32 / size[1] as f32));
        let (camera, settings) = view.unwrap_or((camera, config.settings));
        if view.is_none() {
            self.camera = Some(frame.native_camera.unwrap_or_else(|| camera.view()));
        }
        gpu.draw_camera(
            View {
                model,
                frame,
                camera,
                bounds,
                settings,
                variant: config.variant,
                color_set: config.color_set,
            },
            size,
            if view.is_none() {
                frame.native_camera
            } else {
                None
            },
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
