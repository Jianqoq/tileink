//! A new Rust binary owns a fresh App. Only close the outgoing editor once
//! the replacement has decoded the checkpoint and mounted its window.
pub(crate) mod launch;
use crate::{panel::Panel, project::compile};
use anyhow::{Context, Result, ensure};
use notify::{RecursiveMode, Watcher};
use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};
use tileink_runtime::project::Project;

pub struct Iteration {
    root: RefCell<Option<PathBuf>>,
    watch: RefCell<Option<notify::RecommendedWatcher>>,
    pending: Cell<bool>,
    pub error: RefCell<Option<String>>,
}
pub enum Event {
    Error(String),
    Changed,
    Compiled(Result<PathBuf, String>),
    Ready(Result<(Stamp, std::process::Child), String>),
}
#[derive(PartialEq)]
pub struct Stamp {
    path: Option<PathBuf>,
    split: bool,
    revision: u64,
    selected: usize,
    request: u64,
    dirty: bool,
    camera: tileink_runtime::camera::Orbit,
}
impl Iteration {
    pub fn new(p: Option<&Project>) -> Self {
        Self {
            root: RefCell::new(p.map(|p| p.root.clone())),
            watch: Default::default(),
            pending: Cell::new(false),
            error: Default::default(),
        }
    }
    pub fn disconnect(&self) {
        self.root.take();
        self.watch.take();
        self.pending.set(false);
    }
}
pub fn location(root: &Path, d: &serde_json::Value) -> Option<String> {
    if d["level"] != "error" {
        return None;
    }
    let span = d["spans"]
        .as_array()?
        .iter()
        .find(|s| s["is_primary"] == true)?;
    let path = root.join(span["file_name"].as_str()?).canonicalize().ok()?;
    if !path.starts_with(root) || !path.is_file() {
        return None;
    }
    Some(format!(
        "{}:{}:{}",
        path.display().to_string().trim_start_matches(r"\\?\"),
        span["line_start"].as_u64()?,
        span["column_start"].as_u64()?
    ))
}
pub fn resume_path() -> Option<PathBuf> {
    std::env::args_os()
        .skip(1)
        .find_map(|a| a.to_str()?.strip_prefix("--resume=").map(PathBuf::from))
}
impl Panel {
    pub fn watch_code(&self) -> Result<()> {
        let root = self.iteration.root.borrow();
        let Some(root) = root.as_ref() else {
            return Ok(());
        };
        if let Some(path) = resume_path() {
            let split = path.join("split").is_file();
            if split {
                self.views.toggle(true);
                self.layout_views()?;
            }
        }
        let (send, rx) = std::sync::mpsc::channel();
        let mut watcher =
            notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
                if let Ok(e) = event
                    && !e.kind.is_access()
                    && e.paths.iter().any(|p| {
                        p.extension().is_some_and(|s| s == "rs")
                            || p.file_name().is_some_and(|s| s == "Cargo.toml")
                    })
                {
                    let _ = send.send(());
                }
            })?;
        watcher.watch(root, RecursiveMode::NonRecursive)?;
        watcher.watch(&root.join("src"), RecursiveMode::Recursive)?;
        self.iteration.watch.replace(Some(watcher));
        if let Some(path) = resume_path() {
            std::fs::File::create_new(path.join("ready"))?;
        }
        let tx = self.sender.get().unwrap().clone();
        std::thread::spawn(move || {
            while rx.recv().is_ok() {
                while rx.recv_timeout(Duration::from_millis(450)).is_ok() {}
                if tx.send(Event::Changed).is_err() {
                    break;
                }
            }
        });
        Ok(())
    }
    fn stamp(&self) -> Stamp {
        let s = self.studio.borrow();
        Stamp {
            path: s.path.clone(),
            split: self.views.split.get_val(),
            revision: s.revision(),
            dirty: s.dirty(),
            request: self.request.get(),
            selected: s.selected,
            camera: s.camera,
        }
    }
    fn idle(&self) -> bool {
        self.transport.editing.get_val()
            && self.gesture.get().is_none()
            && !self.settings.open.get_val()
    }
    pub fn try_compile(&self) -> Result<()> {
        if !self.iteration.pending.get() || !self.idle() || self.build.running.get() {
            return Ok(());
        }
        let Some(project) = self.project.borrow().clone() else {
            return Ok(());
        };
        if self.iteration.root.borrow().as_ref() != Some(&project.root) {
            return Ok(());
        }
        self.iteration.pending.set(false);
        self.iteration.error.take();
        self.build.running.set(true);
        self.open_build()?;
        self.build
            .append("Source changed · incremental build".into(), false);
        let tx = self.sender.get().context("window not mounted")?.clone();
        std::thread::spawn(move || {
            let result =
                compile(&project, Some(&tx), "editor", "editor").map_err(|e| format!("{e:#}"));
            let _ = tx.send(Event::Compiled(result));
        });
        Ok(())
    }
    pub fn locate_error(&self) -> Result<()> {
        if let Some(location) = self.iteration.error.borrow().as_ref() {
            self.status.set(location.clone());
            if let Ok(mut child) = Command::new("code").arg("--goto").arg(location).spawn() {
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
            } else if let Ok(mut clipboard) = arboard::Clipboard::new() {
                let _ = clipboard.set_text(location);
            }
        } else {
            self.status.set("No compiler location".into())
        }
        Ok(())
    }
    fn restart(&self, exe: PathBuf) -> Result<()> {
        let dir = tempfile::tempdir()?;
        self.studio.borrow().checkpoint(dir.path())?;
        if self.views.split.get_val() {
            std::fs::write(dir.path().join("split"), [])?;
        }
        let stamp = self.stamp();
        let root = self
            .iteration
            .root
            .borrow()
            .clone()
            .context("project changed")?;
        let tx = self.sender.get().unwrap().clone();
        std::thread::spawn(move || {
            let result = (|| -> Result<_> {
                let mut child = launch::spawn(
                    &exe,
                    &root,
                    [format!("--resume={}", dir.path().display()).into()],
                )?;
                for _ in 0..600 {
                    if dir.path().join("ready").exists() {
                        return Ok((stamp, child));
                    }
                    ensure!(
                        child.try_wait()?.is_none(),
                        "new editor could not restore the session"
                    );
                    std::thread::sleep(Duration::from_millis(50));
                }
                let _ = child.kill();
                let _ = child.wait();
                anyhow::bail!("editor startup timed out")
            })();
            let _ = tx.send(Event::Ready(result.map_err(|e| format!("{e:#}"))));
        });
        Ok(())
    }
    pub fn iterate(&self, event: Event) -> Result<bool> {
        match event {
            Event::Changed => self.iteration.pending.set(true),
            Event::Error(location) => {
                self.iteration.error.borrow_mut().get_or_insert(location);
            }
            Event::Ready(Ok((stamp, mut child))) => {
                if self.idle()
                    && stamp == self.stamp()
                    && !self.iteration.pending.get()
                    && self.iteration.root.borrow().is_some()
                {
                    return Ok(true);
                }
                let _ = child.kill();
                let _ = child.wait();
                self.iteration.pending.set(true);
                self.build.running.set(false);
            }
            Event::Compiled(Ok(exe)) => {
                if self.iteration.pending.get()
                    || !self.idle()
                    || self.iteration.root.borrow().is_none()
                {
                    self.iteration
                        .pending
                        .set(self.iteration.root.borrow().is_some());
                    self.build.running.set(false);
                } else if let Err(e) = self.restart(exe) {
                    self.build.append(format!("Reload failed · {e:#}"), true);
                }
            }
            Event::Ready(Err(e)) | Event::Compiled(Err(e)) => {
                self.build.append(format!("Reload failed · {e}"), true)
            }
        }
        self.try_compile()?;
        Ok(false)
    }
}
#[test]
fn switching_view_or_save_destination_invalidates_handoff() {
    let stamp = |path: &str, split| Stamp {
        path: Some(path.into()),
        split,
        revision: 1,
        selected: 0,
        request: 0,
        dirty: false,
        camera: tileink_runtime::studio::Studio::default().camera,
    };
    assert!(stamp("a", false) != stamp("b", false));
    assert!(stamp("a", false) != stamp("a", true));
}
#[test]
fn compiler_location_only_accepts_primary_project_spans() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().canonicalize().unwrap();
    std::fs::write(root.join("lib.rs"), []).unwrap();
    let mut msg = serde_json::json!({"level":"error","spans":[{"is_primary":true,"file_name":"lib.rs","line_start":7,"column_start":19}]});
    assert!(location(&root, &msg).unwrap().ends_with("lib.rs:7:19"));
    msg["spans"][0]["file_name"] = "../lib.rs".into();
    assert!(location(&root, &msg).is_none());
}
