//! Build explicitly trusted projects. Drain both pipes off the UI
//! thread and locate the executable via Cargo's artifact messages, including
//! workspaces with a non-default target directory.
use crate::panel::{Message, Panel};
use anyhow::{Context, Result, ensure};
use gfx_ui::{elements::DynChildrenHandle, message::MessageSender, var::StateCell};
use std::{
    cell::{Cell, RefCell},
    io::{BufRead, BufReader},
    path::PathBuf,
    process::{Command, Stdio},
};
use tileink_runtime::{editor::Loaded, project::Project};

#[derive(Clone, Copy)]
pub enum CommandId {
    New,
    Open,
    Build,
    Layout,
    Console,
    Export,
}
impl CommandId {
    pub fn label(self) -> &'static str {
        match self {
            Self::New => "New project…",
            Self::Open => "Open project…",
            Self::Export => "Export game…",
            Self::Console => "Console and terminal",
            Self::Layout => "Reset layout",
            Self::Build => "Build and open…",
        }
    }
}
pub struct Build {
    pub open: StateCell<bool>,
    pub console: crate::console::Console,
    pub(crate) running: Cell<bool>,
    pub(crate) log: RefCell<String>,
}
impl Default for Build {
    fn default() -> Self {
        Self {
            open: StateCell::new(false),
            console: Default::default(),
            running: Cell::default(),
            log: RefCell::default(),
        }
    }
}
impl Build {
    pub fn append(&self, line: String, finished: bool) {
        if finished {
            self.running.set(false);
            self.open.set(true);
        }
        let mut log = self.log.borrow_mut();
        crate::console::append(&mut log, &line);
        self.console.build(&log);
    }
}
impl Panel {
    pub fn build_actions(&self, bar: &DynChildrenHandle) -> Result<()> {
        self.console_actions(bar)?;
        self.button(bar, "First error", false, |p| p.locate_error())?;
        self.button(bar, "Copy build log", false, |p| {
            if let Err(e) =
                arboard::Clipboard::new().and_then(|mut c| c.set_text(p.build.log.borrow().clone()))
            {
                p.status.set(e.to_string());
            }
            Ok(())
        })?;
        self.button(bar, "Close", false, |p| {
            p.build.open.set(false);
            Ok(())
        })
    }
    pub fn project_command(&self, command: CommandId) -> Result<()> {
        if matches!(command, CommandId::Console) {
            return self.open_console();
        }
        if !self.transport.editing.get_val() || self.gesture.get().is_some() {
            return Ok(());
        }
        if self.settings.open.get_val() {
            self.toggle_settings()?;
        }
        if matches!(command, CommandId::Layout) {
            if let Some(tx) = self.sender.get() {
                tx.send(crate::dock::Action::Reset)?;
            }
            return Ok(());
        }
        let tx = self.sender.get().context("window not mounted")?.clone();
        let dialog = rfd::FileDialog::new();
        if matches!(command, CommandId::Export) {
            let Some(project) = self.project.borrow().clone() else {
                self.status.set("Open a project to export".into());
                return Ok(());
            };
            if self.build.running.get() {
                return self.open_build();
            }
            if self.studio.borrow().dirty() && !self.save(false) {
                return Ok(());
            }
            let Some(out) = dialog
                .set_title("Compile trusted project · choose a new release directory")
                .set_file_name(format!("{}-Release", project.name))
                .save_file()
            else {
                return Ok(());
            };
            self.iteration.error.take();
            self.open_build()?;
            self.build
                .append("Building release game and packing assets…".into(), false);
            self.build.running.set(true);
            std::thread::spawn(move || {
                let result = export(&project, &out, Some(&tx));
                let message = match result {
                    Ok(p) => format!("Release ready · {}", p.display()),
                    Err(e) => format!("Export failed · {e:#}"),
                };
                let _ = tx.send(Message::Build(message, true));
            });
            return Ok(());
        }
        if matches!(command, CommandId::Build) {
            if self.build.running.get() {
                self.build.open.set(true);
                return Ok(());
            }
            let Some(path) = dialog
                .set_title("Build and run trusted project code")
                .add_filter("Tileink project", &["tkproject"])
                .pick_file()
            else {
                return Ok(());
            };
            if self.studio.borrow().dirty() && !self.save(false) {
                return Ok(());
            }
            self.iteration.error.take();
            self.build.log.borrow_mut().clear();
            self.open_build()?;
            self.build.append("Building project editor…".into(), false);
            self.build.open.set(true);
            std::thread::Builder::new()
                .name("project-build".into())
                .spawn(move || {
                    let status = match build_editor(path, &tx) {
                        Ok(()) => "Build succeeded · launched project editor".into(),
                        Err(e) => format!("Build failed · {e:#}"),
                    };
                    let _ = tx.send(Message::Build(status, true));
                })?;
            self.build.running.set(true);
            return Ok(());
        }
        let path = match command {
            CommandId::New => dialog
                .set_title("Choose a new project folder name")
                .set_file_name("NewGame")
                .save_file(),
            _ => dialog
                .set_title("Open project data")
                .add_filter("Tileink project", &["tkproject"])
                .pick_file(),
        };
        let Some(path) = path else { return Ok(()) };
        let id = self.request.get() + 1;
        self.request.set(id);
        self.status.set("Opening project…".into());
        std::thread::Builder::new()
            .name("open-project".into())
            .spawn(move || {
                let read = || -> Result<_> {
                    let project = if matches!(command, CommandId::New) {
                        Project::create(path)?
                    } else {
                        Project::open(path)?
                    };
                    let loaded = Loaded::open(&project.scene)
                        .context("Custom types require Build and open")?;
                    Ok((project, loaded))
                };
                let _ = tx.send(Message::Project(
                    id,
                    Box::new(read().map_err(|e| format!("{e:#}"))),
                ));
            })?;
        Ok(())
    }
}
fn build_editor(path: PathBuf, tx: &MessageSender) -> Result<()> {
    let project = Project::open(path)?;
    let exe = compile(&project, Some(tx), "editor", "editor")?;
    let mut editor = crate::iteration::launch::spawn(&exe, &project.root, [])?;
    std::thread::spawn(move || {
        let _ = editor.wait();
    });
    Ok(())
}
pub(crate) fn export(
    project: &Project,
    out: &std::path::Path,
    tx: Option<&MessageSender>,
) -> Result<PathBuf> {
    ensure!(!out.try_exists()?, "choose a new release directory");
    let game = compile(project, tx, "game", "desktop")?;
    project.package(&game, out)
}
fn report(tx: Option<&MessageSender>, line: String) {
    if let Some(tx) = tx {
        let _ = tx.send(Message::Build(line, false));
    } else {
        eprintln!("{line}")
    }
}
pub(crate) fn compile(
    project: &Project,
    tx: Option<&MessageSender>,
    bin: &str,
    feature: &str,
) -> Result<PathBuf> {
    ensure!(
        project.root.join("Cargo.toml").is_file(),
        "missing project Cargo.toml"
    );
    let mut command = Command::new("cargo");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let backend = if cfg!(feature = "vulkan") {
        "vulkan"
    } else if cfg!(feature = "metal") {
        "metal"
    } else {
        "dx12"
    };
    if bin == "editor" {
        command.env("CARGO_PROFILE_RELEASE_INCREMENTAL", "true");
    }
    let mut child = command
        .current_dir(&project.root)
        .args([
            "build",
            "--release",
            "--bin",
            bin,
            "--no-default-features",
            "--features",
            &format!("{feature},{backend}"),
            "--message-format=json",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let stderr = child.stderr.take().context("cargo errors")?;
    let sender = tx.cloned();
    let errors = std::thread::spawn(move || {
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            report(sender.as_ref(), line);
        }
    });
    let mut artifact = None;
    for line in BufReader::new(child.stdout.take().context("cargo output")?)
        .lines()
        .map_while(Result::ok)
    {
        let Ok(msg) = serde_json::from_str::<serde_json::Value>(&line) else {
            continue;
        };
        if msg["reason"] == "compiler-message" {
            let diagnostic = &msg["message"];
            if let Some(rendered) = diagnostic["rendered"].as_str() {
                report(tx, rendered.trim_end().into());
            }
            if let Some(tx) = tx
                && let Some(loc) = crate::iteration::location(&project.root, diagnostic)
            {
                let _ = tx.send(crate::iteration::Event::Error(loc));
            }
        }
        if msg["reason"] == "compiler-artifact"
            && msg["target"]["name"] == bin
            && let Some(path) = msg["executable"].as_str()
        {
            artifact = Some(PathBuf::from(path));
        }
    }
    let status = child.wait()?;
    let _ = errors.join();
    ensure!(status.success(), "cargo exited with {status}");
    artifact.context("missing binary")
}
