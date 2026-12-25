//! Scene-player controls. The host owns both input and overlay composition.
//! Only actions that affect sampling can invalidate the renderer's history.
mod paint;
mod stats;
#[cfg(test)]
mod tests;
use crate::{
    blender::{Cache, Filter, RenderRequest},
    controls::Event,
};
use peniko::kurbo::{Point, Rect};
use tileink::{
    TextContext, TextFontSystem,
    native_interop::reflex::Mode as Reflex,
    scene3d::{pbr::RaySettings, sampling::scene::RadianceCache},
};

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Page {
    #[default]
    Render,
    Tuning,
}

#[derive(Clone, Copy, PartialEq)]
enum Action {
    Hide,
    Page(Page),
    Filter(Filter),
    Samples(u32),
    Bounces(u32),
    Lighting(u32),
    Roulette,
    Orca,
    Sharc,
    Reflex(Reflex),
    Queue,
    Exposure(f32),
    Threshold(f32),
    Seeds(f32),
    Voxel(f32),
    Home,
    Save,
}

#[derive(Default)]
pub struct Commands {
    pub home: bool,
    pub save: bool,
}

pub struct Panel {
    pub fonts: TextFontSystem,
    pub text: TextContext,
    pub stats: stats::Stats,
    pub reflex: Reflex,
    pub reflex_unavailable: bool,
    rr_available: bool,
    open: bool,
    page: Page,
    scroll: f64,
    max_scroll: f64,
    extent: Rect,
    targets: Vec<(Rect, Action)>,
}

fn seeds(frame: &RenderRequest) -> f32 {
    frame
        .orca_seed_percent
        .unwrap_or(RadianceCache::DEFAULT_ORCA_SEED_PERCENT)
}
fn voxel(frame: &RenderRequest) -> f32 {
    frame
        .orca_voxel_size
        .unwrap_or(RadianceCache::DEFAULT_ORCA_VOXEL_SIZE)
}
fn threshold(frame: &RenderRequest) -> f32 {
    frame
        .roulette_threshold
        .unwrap_or(RaySettings::DEFAULT_ROULETTE_THRESHOLD)
}

impl Action {
    // Checked twice so rapid clicks in the same pump cannot enable mutually
    // incompatible options using hit targets left over from the last frame.
    fn enabled(self, f: &RenderRequest, panel: &Panel) -> bool {
        let cached = f.cache != Cache::Off || f.sharc;
        let full = f.trace_percent.unwrap_or(100) == 100;
        match self {
            Self::Filter(Filter::Off) => full,
            Self::Filter(_) => panel.rr_available,
            Self::Samples(n) => n == 1 || !cached && full,
            Self::Bounces(n) => n <= 32 && (!cached || n >= 2),
            Self::Lighting(n) => n == 100 || f.can_subsample(),
            Self::Orca if f.cache == Cache::Orca => true,
            Self::Sharc if f.sharc => true,
            Self::Orca | Self::Sharc => full && f.samples == 1 && f.bounces >= 2,
            Self::Roulette => f.bounces >= 2,
            Self::Reflex(m) => m == Reflex::Off || !panel.reflex_unavailable,
            Self::Exposure(ev) => (-20.0..=20.0).contains(&ev),
            Self::Threshold(t) => {
                f.path_roulette && f.bounces >= 2 && t > 0. && t <= 1. && t != threshold(f)
            }
            Self::Seeds(s) => {
                f.cache == Cache::Orca
                    && f.samples == 1
                    && f.bounces >= 2
                    && s > 0.
                    && s <= 100.
                    && s != seeds(f)
            }
            Self::Voxel(v) => {
                f.cache == Cache::Orca && seeds(f) < 100. && v.is_normal() && v.recip().is_normal()
            }
            _ => true,
        }
    }
}

impl Panel {
    pub fn new(reflex: Reflex, rr_available: bool) -> Self {
        let mut fonts = TextFontSystem::new();
        for font in [
            include_bytes!("../../src/svg/fonts/NotoSans-Regular.ttf").as_slice(),
            include_bytes!("../../src/svg/fonts/NotoSans-Bold.ttf").as_slice(),
        ] {
            fonts.db_mut().load_font_data(font.to_vec());
        }
        Self {
            fonts,
            text: TextContext::new(),
            stats: stats::Stats::default(),
            reflex,
            reflex_unavailable: false,
            rr_available,
            open: false,
            page: Page::Render,
            scroll: 0.,
            max_scroll: 0.,
            extent: Rect::ZERO,
            targets: Vec::new(),
        }
    }

    pub fn contains(&self, cursor: Option<Point>) -> bool {
        self.open && cursor.is_some_and(|p| self.extent.contains(p))
    }

    /// Drive the normal event and hit-test paths in the hidden player smoke run.
    pub fn smoke_event(&self, count: u32) -> Option<Event> {
        let page = match count {
            1 | 3 | 4 => return Some(Event::TogglePanel),
            9 => Page::Tuning,
            12 => Page::Render,
            _ => return None,
        };
        self.targets
            .iter()
            .find(|(_, action)| *action == Action::Page(page))
            .map(|(r, _)| Event::Click(r.center()))
    }

    pub fn verify_smoke(&self, count: u32, timed: bool) -> crate::Result {
        if !self.open || (self.page == Page::Tuning) != (count == 11) || self.targets.is_empty() {
            return Err("Scene player panel did not respond to input".into());
        }
        if timed && self.stats.gpu_ms().is_none() {
            return Err("Missing GPU timings for the scene".into());
        }
        Ok(())
    }

    pub fn input(
        &mut self,
        frame: &mut RenderRequest,
        cursor: Option<Point>,
        events: impl IntoIterator<Item = Event>,
    ) -> Commands {
        let mut commands = Commands::default();
        for event in events {
            match event {
                Event::TogglePanel => {
                    self.open = !self.open;
                    self.targets.clear();
                }
                Event::Home => commands.home = true,
                Event::Scroll(delta) if self.contains(cursor) => {
                    self.scroll = (self.scroll - delta * 60.).clamp(0., self.max_scroll);
                    self.targets.clear();
                }
                Event::Click(p) if self.open => {
                    if let Some(&(_, action)) =
                        self.targets.iter().find(|(rect, _)| rect.contains(p))
                        && action.enabled(frame, self)
                    {
                        self.apply(action, frame, &mut commands);
                    }
                }
                _ => {}
            }
        }
        commands
    }

    fn apply(&mut self, action: Action, f: &mut RenderRequest, commands: &mut Commands) {
        match action {
            Action::Hide => {
                self.open = false;
                self.targets.clear();
            }
            Action::Page(page) => {
                self.page = page;
                self.scroll = 0.;
                self.targets.clear();
            }
            Action::Home => commands.home = true,
            Action::Save => commands.save = true,
            Action::Reflex(m) => {
                if self.reflex != m {
                    self.reflex = m;
                    self.stats.reset();
                }
            }
            Action::Queue => {
                f.queue_ahead = !f.queue_ahead;
                self.stats.reset();
            }
            Action::Exposure(ev) => f.display_exposure = ev,
            _ => {
                match action {
                    Action::Filter(value) if value != f.filter => f.filter = value,
                    Action::Samples(n) if n != f.samples => f.samples = n,
                    Action::Bounces(n) if n != f.bounces => f.bounces = n,
                    Action::Lighting(n) if n != f.trace_percent.unwrap_or(100) => {
                        f.trace_percent = Some(n);
                    }
                    Action::Roulette => f.path_roulette = !f.path_roulette,
                    Action::Orca => {
                        f.cache = if f.cache == Cache::Off {
                            Cache::Orca
                        } else {
                            Cache::Off
                        }
                    }
                    Action::Sharc => f.sharc = !f.sharc,
                    Action::Threshold(t) => f.roulette_threshold = Some(t),
                    Action::Seeds(s) => f.orca_seed_percent = Some(s),
                    Action::Voxel(v) => f.orca_voxel_size = Some(v),
                    _ => return,
                }
                f.reset = true;
                self.stats.reset();
            }
        }
    }
}
