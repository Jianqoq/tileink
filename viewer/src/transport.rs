//! Playback advances only after presentation. A single outstanding wakeup
//! caps the rate without sleeping on the UI thread or polling while paused.
use crate::panel::{Message, Panel};
use anyhow::{Context, Result};
use gfx_ui::{
    build::Widget,
    elements::{DynChildrenHandle, Text},
    var::{State, StateCell},
};
use std::{
    cell::{Cell, RefCell},
    sync::mpsc,
    time::{Duration, Instant},
};
use tileink_runtime::playback::{Mode, Playback};

pub struct Transport {
    pub editing: StateCell<bool>,
    pub game: RefCell<Playback>,
    bar: DynChildrenHandle,
    clock: RefCell<Option<mpsc::Sender<(Instant, u64)>>>,
    pending: Cell<Option<u64>>,
    last: Cell<Instant>,
    time: State<String>,
    agent: Cell<usize>,
    trace: State<String>,
}
impl Transport {
    pub fn new(bar: DynChildrenHandle) -> Self {
        Self {
            editing: StateCell::new(true),
            game: RefCell::default(),
            bar,
            clock: RefCell::default(),
            pending: Cell::default(),
            last: Cell::new(Instant::now()),
            time: State::default(),
            agent: Cell::new(0),
            trace: State::default(),
        }
    }
    pub fn mode(&self) -> Mode {
        self.game.borrow().mode()
    }
    pub fn schedule(&self, id: u64, fps: u32) {
        if self.pending.get() == Some(id) {
            return;
        }
        if let Some(tx) = self.clock.borrow().as_ref() {
            let deadline = self.last.get() + Duration::from_secs_f64(1. / f64::from(fps));
            if tx.send((deadline, id)).is_ok() {
                self.pending.set(Some(id));
            }
        }
    }
    fn timecode(&self) {
        let game = self.game.borrow();
        let label = game
            .world()
            .and_then(|w| crate::routes::trace(w, self.agent.get()))
            .unwrap_or_default();
        if *self.trace.get_ref() != label {
            self.trace.set(label);
        }
        let frames = game.ticks();
        self.time.set(format!(
            "  {:02}:{:02}:{:02}     ·     60 Hz",
            frames / 3600,
            frames / 60 % 60,
            frames % 60
        ));
    }
}
impl Panel {
    pub fn transport_bar(&self) -> Result<()> {
        let t = &self.transport;
        let bar = &t.bar;
        bar.clear()?;
        let mode = t.mode();
        t.editing.set(mode == Mode::Edit);
        self.dock.editing(mode == Mode::Edit);
        self.layout_views()?;
        if mode == Mode::Edit {
            self.try_compile()?;
        }
        self.update_mode();
        self.profiler_tools()?;
        self.button(bar, "Profiler", self.profiler.open.get_val(), |p| {
            p.profiler.open.set(!p.profiler.open.get_val());
            p.transport_bar()?;
            p.navigate(|_| {});

            Ok(())
        })?;
        self.button(bar, "Split view", self.views.split.get_val(), |p| {
            p.views.toggle(p.transport.editing.get_val());
            p.transport_bar()?;
            p.navigate(|_| {});
            Ok(())
        })?;
        if mode == Mode::Edit {
            self.viewport_tools()?;
            return self.button(bar, "Play", true, |p| p.start_game());
        }
        self.viewport_tools.clear()?;
        t.timecode();
        let time = t.time.clone();
        let color = self.theme.tokens.get_val().muted_foreground;
        self.viewport_tools.push_with::<Text, _>(move |label, _| {
            label
                .text(&time)
                .font_size(12.)
                .line_height(17.)
                .color(color)
                .family(gfx_ui_shadcn::theme::FONT_FAMILY)
                .automation_id("timecode");
            label.semantics_handle().set_name(&time);
            Ok(())
        })?;
        if t.game
            .borrow()
            .world()
            .and_then(|w| w.get_resource::<tileink_runtime::navigation::Navigation>())
            .is_some_and(|n| !n.0.is_empty())
        {
            self.button(&self.viewport_tools, "AI", false, |p| {
                p.transport
                    .agent
                    .set(p.transport.agent.get().wrapping_add(1));
                p.transport.timecode();
                Ok(())
            })?;
            let info = t.trace.clone();
            self.viewport_tools.push_with::<Text, _>(move |label, _| {
                label
                    .text(&info)
                    .font_size(12.)
                    .line_height(18.)
                    .family(gfx_ui_shadcn::theme::FONT_FAMILY)
                    .color(color)
                    .automation_id("Behavior trace");
                label.semantics_handle().set_name(&info);
                Ok(())
            })?;
        }
        if mode == Mode::Playing {
            self.button(bar, "Pause", true, |p| {
                p.transport.game.borrow_mut().pause();
                p.refresh_transport()
            })?;
        } else {
            if !self.studio.borrow().model.rigs.is_empty() {
                for (label, next, dt) in [
                    ("−0.1 s", false, -0.1),
                    ("+0.1 s", false, 0.1),
                    ("Next clip", true, 0.),
                ] {
                    self.button(bar, label, false, move |p| {
                        p.transport.game.borrow_mut().seek_animation(next, dt);
                        p.navigate(|_| {});
                        Ok(())
                    })?;
                }
            }
            self.button(bar, "Resume", true, |p| {
                p.transport.game.borrow_mut().resume();
                p.refresh_transport()
            })?;
            self.button(bar, "Step", false, |p| {
                p.transport.game.borrow_mut().step();
                p.refresh_transport()
            })?;
        }
        self.button(bar, "Stop", false, |p| {
            p.transport.game.borrow_mut().stop();
            tracing::info!("Play stopped");
            p.refresh_transport()
        })
    }
    fn start_game(&self) -> Result<()> {
        if self.gesture.get().is_some() || !self.transport.editing.get_val() {
            return Ok(());
        }
        let sender = self.sender.get().context("window not mounted")?.clone();
        let (tx, rx) = mpsc::channel::<(Instant, u64)>();
        std::thread::Builder::new()
            .name("preview-clock".into())
            .spawn(move || {
                while let Ok((deadline, id)) = rx.recv() {
                    std::thread::sleep(deadline.saturating_duration_since(Instant::now()));
                    if sender.send(Message::Tick(id)).is_err() {
                        break;
                    }
                }
            })?;
        self.transport.clock.replace(Some(tx));
        // Retire pending file responses before snapshotting the active document.
        self.request.set(self.request.get() + 1);
        self.samples.set(0);
        {
            let s = self.studio.borrow();
            self.views.saved.set(Some((s.camera, s.settings)));
            self.transport.game.borrow_mut().play(&s);
            tracing::info!("Play started · {}", s.model.name);
        }
        self.refresh_transport()
    }
    pub fn refresh_transport(&self) -> Result<()> {
        self.transport.last.set(Instant::now());
        self.transport.pending.set(None);
        self.transport_bar()?;
        if self.transport.mode() == Mode::Edit {
            self.transport.clock.take();
            self.navigate(|s| s.reset_history());
        } else if self.transport.mode() == Mode::Paused {
            // Finish reconstruction without advancing simulation or input.
            self.navigate(|_| {});
        } else {
            self.publish();
        }
        Ok(())
    }
    pub fn tick(&self, id: u64) -> Result<()> {
        let t = &self.transport;
        if t.pending.get() != Some(id) || t.mode() != Mode::Playing {
            return Ok(());
        }
        t.pending.set(None);
        let elapsed = t.last.replace(Instant::now()).elapsed();
        t.game.borrow_mut().advance(elapsed);
        if t.mode() == Mode::Edit {
            return self.refresh_transport();
        }
        t.timecode();
        self.publish();
        Ok(())
    }
}
