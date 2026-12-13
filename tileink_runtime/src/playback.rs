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
}
impl Playback {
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
        let mut app = studio.game_app();
        configure(&mut app);
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::ZERO));
        app.finish();
        app.cleanup();
        app.update();
        self.live = Some(Session {
            app,
            renderer: GameRenderer::default(),
            paused: false,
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
    pub fn step(&mut self) -> bool {
        self.mode() == Mode::Paused && self.tick(TimeUpdateStrategy::FixedTimesteps(1))
    }
    fn tick(&mut self, clock: TimeUpdateStrategy) -> bool {
        let Some(s) = &mut self.live else {
            return false;
        };
        s.app.insert_resource(clock);
        s.app.update();
        if s.app.should_exit().is_some() {
            self.stop();
        }
        true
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
    pub fn settings(&self) -> Option<bevy_tileink::Settings> {
        self.world().map(|w| w.resource::<WindowScene>().settings)
    }
    pub fn overlay(&self, c: &mut Canvas, size: [u32; 2]) {
        if let Some(hud) = self.world().and_then(|w| w.get_resource::<Overlay>()) {
            (hud.0)(c, size);
        }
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
        let input = GameInput::from_world(s.app.world())
            .ok_or_else(|| NativeError::Recording("no active game model".into()))?;
        let image = s.renderer.draw(ctx, size, input)?;
        Ok((image, s.renderer.stats().to_owned()))
    }
}
