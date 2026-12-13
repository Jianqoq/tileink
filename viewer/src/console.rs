//! Build output, tracing events and an explicitly opened PTY have separate
//! lifetimes. The shell is never started by opening project data.
use crate::panel::Panel;
use anyhow::{Context, Result};
use gfx_ui::{
    build::{BuildContext, Widget},
    elements::DynChildrenHandle,
    layout::StyleExt,
    message::MessageSender,
    prelude::*,
    var::{State, StateCell},
};
use gfx_ui_shadcn::input::{Input, InputEvents, InputProps, InputState};
use portable_pty::{CommandBuilder, PtySize};
use std::{
    cell::{Cell, RefCell},
    io::{Read, Write},
    path::Path,
    rc::Rc,
    sync::mpsc,
};
pub enum Event {
    Submitted(String),
    Log(String),
    Screen(u64, String, bool),
}
pub struct Shell {
    child: Box<dyn portable_pty::Child + Send + Sync>,
    _master: Box<dyn portable_pty::MasterPty + Send>,
    input: mpsc::SyncSender<Vec<u8>>,
}
impl Drop for Shell {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl Shell {
    fn start(root: &Path, mut output: impl FnMut(String, bool) + Send + 'static) -> Result<Self> {
        let pair = portable_pty::native_pty_system().openpty(PtySize {
            cols: 132,
            rows: 7,
            pixel_width: 0,
            pixel_height: 0,
        })?;
        let mut command = CommandBuilder::new(if cfg!(windows) { "cmd.exe" } else { "/bin/sh" });
        if cfg!(windows) {
            command.arg("/D");
        }
        command.cwd(root);
        let mut reader = pair.master.try_clone_reader()?;
        let mut writer = pair.master.take_writer()?;
        let child = pair.slave.spawn_command(command)?;
        let (input, rx) = mpsc::sync_channel::<Vec<u8>>(64);
        std::thread::spawn(move || {
            while let Ok(bytes) = rx.recv() {
                if writer
                    .write_all(&bytes)
                    .and_then(|_| writer.flush())
                    .is_err()
                {
                    break;
                }
            }
        });
        // Windows ConPTY asks for the cursor position before starting the
        // shell. Answer DSR even when the escape spans two read packets.
        let responses = input.clone();
        std::thread::spawn(move || {
            let mut suffix = [0; 4];
            let mut screen = vt100::Parser::new(7, 132, 256);
            let mut bytes = [0; 8192];
            while let Ok(n) = reader.read(&mut bytes) {
                if n == 0 {
                    break;
                }
                for &byte in &bytes[..n] {
                    suffix.rotate_left(1);
                    suffix[3] = byte;
                    screen.process(std::slice::from_ref(&byte));
                    if suffix == *b"\x1b[6n" {
                        let (row, col) = screen.screen().cursor_position();
                        let _ = responses
                            .try_send(format!("\x1b[{};{}R", row + 1, col + 1).into_bytes());
                    }
                }
                output(screen.screen().contents(), false);
            }
            output(
                format!("{}\n[Shell exited]", screen.screen().contents()),
                true,
            );
        });
        Ok(Self {
            input,
            child,
            _master: pair.master,
        })
    }
    fn write(&self, input: Vec<u8>) -> Result<()> {
        self.input
            .try_send(input)
            .context("terminal input queue unavailable")
    }
}
#[derive(Clone, Copy, PartialEq, Default)]
enum Tab {
    #[default]
    Build,
    Console,
    Terminal,
}
#[derive(Default)]
pub struct Console {
    tab: Cell<Tab>,
    shell: RefCell<Option<Shell>>,
    generation: Cell<u64>,
    logs: RefCell<String>,
    screen: RefCell<String>,
    offset: Cell<usize>,
    pub tail: State<String>,
    pub typing: StateCell<bool>,
    input: InputState,
}
pub fn append(log: &mut String, line: &str) {
    log.push_str(line.trim_end());
    log.push('\n');
    if log.len() > 1024 * 1024 {
        let start = log.ceil_char_boundary(log.len() - 768 * 1024);
        log.drain(..start);
    }
}
impl Console {
    pub fn disconnect(&self) {
        self.generation.set(self.generation.get() + 1);
        self.shell.take();
        self.screen.borrow_mut().clear();
        self.tab.set(Tab::Build);
        self.typing.set(false);
        self.tail.set(String::new());
    }
    pub fn build(&self, log: &str) {
        if self.tab.get() == Tab::Build {
            self.show(log)
        }
    }
    fn show(&self, log: &str) {
        let mut rows = log
            .lines()
            .rev()
            .skip(self.offset.get())
            .take(7)
            .collect::<Vec<_>>();
        rows.reverse();
        self.tail.set(rows.join("\n"));
    }
}
impl Panel {
    pub fn console_event(&self, event: Event) {
        let c = &self.build.console;
        match event {
            Event::Submitted(value) => {
                if *c.input.value.get_ref() == value {
                    c.input.value.set(String::new());
                }
            }
            Event::Log(text) => {
                append(&mut c.logs.borrow_mut(), &text);
                if c.tab.get() == Tab::Console {
                    c.show(&c.logs.borrow())
                }
            }
            Event::Screen(id, screen, done) if c.generation.get() == id => {
                if done {
                    c.shell.take();
                }
                c.screen.replace(screen);
                if c.tab.get() == Tab::Terminal {
                    c.show(&c.screen.borrow())
                }
            }
            _ => {}
        }
    }
    fn show_tab(&self, tab: Tab) -> Result<()> {
        let c = &self.build.console;
        self.build.open.set(true);
        c.offset.set(0);
        if tab == Tab::Terminal && c.shell.borrow().is_none() {
            let root = self
                .project
                .borrow()
                .as_ref()
                .map(|p| p.root.clone())
                .unwrap_or(std::env::current_dir()?);
            let tx = self.sender.get().context("window not mounted")?.clone();
            let id = c.generation.get() + 1;
            c.generation.set(id);
            match Shell::start(&root, move |s, done| {
                let _ = tx.send(Event::Screen(id, s, done));
            }) {
                Ok(shell) => {
                    c.shell.replace(Some(shell));
                }
                Err(e) => {
                    self.status.set(format!("Terminal unavailable · {e}"));
                    return Ok(());
                }
            }
        }
        c.tab.set(tab);
        c.typing.set(tab == Tab::Terminal);
        self.refresh_console();
        Ok(())
    }
    fn refresh_console(&self) {
        let c = &self.build.console;
        match c.tab.get() {
            Tab::Build => c.show(&self.build.log.borrow()),
            Tab::Console => c.show(&c.logs.borrow()),
            Tab::Terminal => c.show(&c.screen.borrow()),
        }
    }
    pub fn open_console(&self) -> Result<()> {
        self.show_tab(Tab::Console)
    }
    pub fn open_build(&self) -> Result<()> {
        self.show_tab(Tab::Build)
    }
    pub fn console_actions(&self, bar: &DynChildrenHandle) -> Result<()> {
        for (name, tab) in [
            ("Build", Tab::Build),
            ("Console", Tab::Console),
            ("Terminal", Tab::Terminal),
        ] {
            self.button(bar, name, false, move |p| p.show_tab(tab))?;
        }
        self.button(bar, "Earlier", false, |p| {
            let c = &p.build.console;
            let lines = match c.tab.get() {
                Tab::Build => p.build.log.borrow().lines().count(),
                Tab::Console => c.logs.borrow().lines().count(),
                Tab::Terminal => 0,
            };
            c.offset
                .set((c.offset.get() + 6).min(lines.saturating_sub(7)));
            p.refresh_console();
            Ok(())
        })?;
        self.button(bar, "Latest", false, |p| {
            p.build.console.offset.set(0);
            p.refresh_console();
            Ok(())
        })?;
        self.button(bar, "Interrupt", false, |p| {
            if let Some(s) = p.build.console.shell.borrow().as_ref() {
                s.write(vec![3])?
            }
            Ok(())
        })?;
        self.button(bar, "End shell", false, |p| {
            p.build.console.disconnect();
            p.open_console()
        })
    }
    pub fn bind_terminal(&self, ctx: &mut BuildContext, input: &mut Box<Input>) -> Result<()> {
        let state = &self.build.console.input;
        let p = self.clone();
        input.configure(
            ctx,
            &self.theme,
            state,
            InputProps {
                accessible_name: "Terminal input",
                placeholder: "Enter a command…",
            },
            InputEvents {
                on_submit: Some(Rc::new(move |value| {
                    if let Some(s) = p.build.console.shell.borrow().as_ref()
                        && let Err(e) = s.write(format!("{value}\r").into_bytes())
                    {
                        p.status.set(e.to_string());
                        return Ok(());
                    }
                    // on_submit still holds the input value. Clear only after
                    // dispatch and only if no further edits have arrived.
                    if let Some(tx) = p.sender.get() {
                        tx.send(Event::Submitted(value.into()))?;
                    }
                    Ok(())
                })),
                ..Default::default()
            },
        )?;
        input
            .visible(&self.build.console.typing)
            .automation_id("terminal-input")
            .height(px(30.));
        Ok(())
    }
}
struct LogWriter(MessageSender);
impl Write for LogWriter {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        let _ = self.0.send(Event::Log(String::from_utf8_lossy(b).into()));
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
pub fn capture(tx: MessageSender) {
    let _ = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::INFO)
        .with_ansi(false)
        .without_time()
        .with_writer(move || LogWriter(tx.clone()))
        .try_init();
    tracing::info!("Studio console ready");
}
#[test]
fn log_limit_respects_utf8() {
    let mut log = String::new();
    append(&mut log, &"视".repeat(360_000));
    append(&mut log, "ready");
    assert!(log.len() < 1024 * 1024 && log.ends_with("ready\n"))
}
#[test]
fn pty_keeps_shell_state_and_accepts_input() -> Result<()> {
    let (send, rx) = mpsc::channel();
    let dir = tempfile::tempdir()?;
    let shell = Shell::start(dir.path(), move |s, _| {
        let _ = send.send(s);
    })?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    // Commands submitted while the PTY is still starting must survive
    // the initial cursor position negotiation.
    let command = if cfg!(windows) {
        "set TK_TEST=42\recho value-%TK_TEST%\r"
    } else {
        "TK_TEST=42\recho value-$TK_TEST\r"
    };
    shell.write(command.as_bytes().to_vec())?;
    loop {
        let screen =
            rx.recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))?;
        if screen.contains("value-42") {
            break;
        }
    }
    Ok(())
}
