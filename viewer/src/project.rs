//! Only the explicit build command runs Cargo. Drain both pipes off the UI
//! thread and locate the executable via Cargo's artifact messages, including
//! workspaces with a non-default target directory.
use crate::panel::{Message, Panel};
use anyhow::{Context, Result, ensure};
use gfx_ui::{
    elements::DynChildrenHandle,
    message::MessageSender,
    var::{State, StateCell},
};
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
}
impl CommandId {
    pub fn label(self) -> &'static str {
        match self {
            Self::New => "New project…",
            Self::Open => "Open project…",
            Self::Build => "Build and open…",
        }
    }
}
pub struct Build {
    pub open: StateCell<bool>,
    pub tail: State<String>,
    running: Cell<bool>,
    log: RefCell<String>,
}
impl Default for Build {
    fn default() -> Self {
        Self {
            open: StateCell::new(false),
            tail: State::default(),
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
        log.push_str(&line);
        log.push('\n');
        if log.len() > 1024 * 1024 {
            let start = log.ceil_char_boundary(log.len() - 768 * 1024);
            log.drain(..start);
        }
        let mut lines = log.lines().rev().take(6).collect::<Vec<_>>();
        lines.reverse();
        self.tail.set(lines.join("\n"));
    }
}
impl Panel {
    pub fn build_actions(&self, bar: &DynChildrenHandle) -> Result<()> {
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
        if !self.transport.editing.get_val() || self.gesture.get().is_some() {
            return Ok(());
        }
        if self.settings.open.get_val() {
            self.toggle_settings()?;
        }
        let tx = self.sender.get().context("window not mounted")?.clone();
        let dialog = rfd::FileDialog::new();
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
            self.build.log.borrow_mut().clear();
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
    let mut child = command
        .current_dir(&project.root)
        .args([
            "build",
            "--release",
            "--bin",
            "editor",
            "--no-default-features",
            "--features",
            &format!("editor,{backend}"),
            "--message-format=json-render-diagnostics",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let stderr = child.stderr.take().context("cargo errors")?;
    let sender = tx.clone();
    let errors = std::thread::spawn(move || {
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            let _ = sender.send(Message::Build(line, false));
        }
    });
    let mut editor = None;
    for line in BufReader::new(child.stdout.take().context("cargo output")?)
        .lines()
        .map_while(Result::ok)
    {
        if let Ok(msg) = serde_json::from_str::<serde_json::Value>(&line)
            && msg["reason"] == "compiler-artifact"
            && msg["target"]["name"] == "editor"
            && let Some(path) = msg["executable"].as_str()
        {
            editor = Some(PathBuf::from(path));
        }
    }
    let status = child.wait()?;
    let _ = errors.join();
    ensure!(status.success(), "cargo exited with {status}");
    let mut editor = Command::new(editor.context("missing editor binary")?)
        .current_dir(project.root)
        .spawn()?;
    std::thread::spawn(move || {
        let _ = editor.wait();
    });
    Ok(())
}
