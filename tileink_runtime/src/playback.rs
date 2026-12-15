//! A play session owns a separate App and disposable GPU history. Stopping
//! drops it, so even a game that despawns everything cannot damage the document.
use crate::studio::Studio;
use bevy_app::App;
use bevy_ecs::prelude::*;
use bevy_tileink::{
    WindowScene,
    render::{GameInput, GameRenderer, Overlay},
};
use bevy_time::{Fixed, Time, TimeUpdateStrategy};
use std::time::Duration;
use tileink::{Canvas, NativeContext, NativeError, NativeTexture};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Edit,
    Playing,
    Paused,
}
#[derive(Default)]
pub struct Playback {
    live: Option<Session>,
}
struct Session {
    app: App,
    renderer: GameRenderer,
    paused: bool,
    input: crate::input::PreviewInput,
}
impl Playback {
    pub fn profiles(
        &self,
        game: bool,
    ) -> Option<&std::collections::VecDeque<crate::gpu::FrameProfile>> {
        self.live.as_ref()?.renderer.profiles(game)
    }
    pub fn mode(&self) -> Mode {
        match self.live.as_ref() {
            None => Mode::Edit,
            Some(s) if s.paused => Mode::Paused,
            Some(_) => Mode::Playing,
        }
    }
    pub fn play(&mut self, studio: &Studio) -> bool {
        self.play_with(studio, |_| {})
    }
    /// Register project-specific systems before Startup. The first frame is
    /// initialized with zero delta, matching Bevy's normal time initialization.
    pub fn play_with(&mut self, studio: &Studio, configure: impl FnOnce(&mut App)) -> bool {
        if self.live.is_some() {
            return false;
        }
        let mut app = studio.game_app_with(|app| {
            configure(app);
            app.insert_resource(crate::input::Capture(true))
                .add_systems(
                    bevy_app::PreUpdate,
                    crate::input::gate_controllers.after(bevy_input::InputSystems),
                );
            app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::ZERO));
        });
        app.update();
        self.live = Some(Session {
            app,
            renderer: studio
                .gpu
                .as_ref()
                .map(|g| GameRenderer::from_view(&studio.model, g))
                .unwrap_or_default(),
            paused: false,
            input: Default::default(),
        });
        true
    }
    pub fn pause(&mut self) -> bool {
        self.set_paused(true)
    }
    pub fn resume(&mut self) -> bool {
        self.set_paused(false)
    }
    fn set_paused(&mut self, value: bool) -> bool {
        let Some(s) = &mut self.live else {
            return false;
        };
        if s.paused == value {
            return false;
        }
        if value {
            s.input.blur(s.app.world_mut());
        } else {
            s.input.push(crate::input::Input::Focus, s.app.world_mut());
        }
        s.paused = value;
        true
    }
    /// Ignore suspended time and bound catch-up after slow GPU/window frames.
    pub fn advance(&mut self, dt: Duration) -> bool {
        if dt.is_zero() || self.mode() != Mode::Playing {
            return false;
        }
        self.tick(TimeUpdateStrategy::ManualDuration(
            dt.min(Duration::from_millis(100)),
        ))
    }
    /// Scrub the paused game without advancing the fixed game clock.
    pub fn seek_animation(&mut self, next: bool, delta: f32) -> bool {
        if !delta.is_finite() {
            return false;
        }
        let Some(s) = self.live.as_mut().filter(|s| s.paused) else {
            return false;
        };
        if !crate::animation::seek(s.app.world_mut(), next, delta) {
            return false;
        }
        crate::animation::sample(s.app.world_mut());
        true
    }
    pub fn step(&mut self) -> bool {
        self.mode() == Mode::Paused && self.tick(TimeUpdateStrategy::FixedTimesteps(1))
    }
    fn tick(&mut self, clock: TimeUpdateStrategy) -> bool {
        let Some(s) = &mut self.live else {
            return false;
        };
        s.input.flush(s.app.world_mut());
        s.app.insert_resource(clock);
        s.app.update();
        if s.app.should_exit().is_some() {
            self.stop();
        }
        true
    }
    pub fn input(&mut self, event: crate::input::Input) {
        if let Some(s) = self.live.as_mut().filter(|s| !s.paused) {
            s.input.push(event, s.app.world_mut());
        }
    }
    pub fn stop(&mut self) -> bool {
        self.live.take().is_some()
    }
    pub fn world(&self) -> Option<&World> {
        self.live.as_ref().map(|s| s.app.world())
    }
    pub fn ticks(&self) -> u64 {
        self.world().map_or(0, |w| {
            let t = w.resource::<Time<Fixed>>();
            (t.elapsed().as_nanos() / t.timestep().as_nanos()) as u64
        })
    }
    /// Keep the game World, simulation clock and camera. The renderer notices
    /// the new shared asset revision and updates only changed geometry.
    pub fn reload_assets(&mut self, studio: &Studio) {
        if let Some(s) = &mut self.live {
            crate::library::update_world(s.app.world_mut(), studio);
            if s.paused {
                crate::animation::sample(s.app.world_mut());
            }
        }
    }
    pub fn settings(&self) -> Option<bevy_tileink::Settings> {
        self.world().map(|w| w.resource::<WindowScene>().settings)
    }
    pub fn backdrop(&self, canvas: &mut Canvas, width: f64, height: f64) {
        if let Some(hud) = self.world().and_then(|w| w.get_resource::<Overlay>()) {
            (hud.background)(canvas, width, height)
        } else {
            crate::backdrop(canvas, width, height)
        }
    }
    pub fn overlay(&self, c: &mut Canvas, size: [u32; 2]) {
        if let Some(hud) = self.world().and_then(|w| w.get_resource::<Overlay>()) {
            hud.paint(c, size);
        }
        if let Some(s) = &self.live {
            let w = s.app.world();
            let frame = w.resource::<bevy_tileink::RenderFrame>();
            let camera = frame
                .native_camera
                .or_else(|| frame.camera.map(|c| c.view()))
                .or_else(|| s.renderer.camera())
                .unwrap_or_default();
            w.resource::<bevy_tileink::ui::UiFrame>().paint(
                c,
                glam::Vec2::new(size[0] as f32, size[1] as f32),
                camera,
            );
        }
    }
    pub fn configure_view(&mut self, filter: crate::studio::Filter, scale: f32) {
        if let Some(s) = &mut self.live {
            let mut scene = s.app.world_mut().resource_mut::<WindowScene>();
            scene.settings.filter = filter;
            scene.settings.scale = scale.clamp(0.5, 1.5);
        }
    }
    pub fn draw_scene(
        &mut self,
        ctx: &NativeContext,
        size: [u32; 2],
        camera: crate::camera::Orbit,
        settings: crate::studio::Settings,
    ) -> Result<(NativeTexture, String), NativeError> {
        let s = self
            .live
            .as_mut()
            .ok_or_else(|| NativeError::Recording("preview has stopped".into()))?;
        let input = GameInput::from_world(s.app.world())
            .ok_or_else(|| NativeError::Recording("no active game model".into()))?;
        let image = s
            .renderer
            .draw_view(ctx, size, input, Some((camera, settings)))?;
        Ok((image, s.renderer.observer_stats().to_owned()))
    }
    pub fn draw(
        &mut self,
        ctx: &NativeContext,
        size: [u32; 2],
    ) -> Result<(NativeTexture, String), NativeError> {
        let s = self
            .live
            .as_mut()
            .ok_or_else(|| NativeError::Recording("preview has stopped".into()))?;
        let support = bevy_tileink::ReconstructionSupport::query(ctx);
        if s.app
            .world()
            .get_resource::<bevy_tileink::ReconstructionSupport>()
            != Some(&support)
        {
            s.app.world_mut().insert_resource(support);
        }
        let input = GameInput::from_world(s.app.world())
            .ok_or_else(|| NativeError::Recording("no active game model".into()))?;
        let image = s.renderer.draw(ctx, size, input)?;
        if let Some(mut feedback) = s
            .app
            .world_mut()
            .get_resource_mut::<bevy_tileink::render::WaterFeedback>()
        {
            *feedback = s.renderer.water_feedback();
        }
        Ok((image, s.renderer.stats().to_owned()))
    }
}
