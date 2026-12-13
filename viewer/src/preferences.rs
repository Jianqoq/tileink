//! Per-user preferences live outside scene files and undo history. Automated
//! window runs use in-memory defaults and never modify the user's profile.
use crate::commands::Action;
use anyhow::{Result, ensure};
use gfx_ui::{command::Shortcut, input::Key};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Binding {
    pub key: char,
    pub shift: bool,
}
impl Binding {
    pub fn shortcut(self) -> Shortcut {
        let k = Shortcut::new(Key::Character(self.key.to_string()));
        let k = if cfg!(target_os = "macos") {
            k.super_key()
        } else {
            k.control()
        };
        if self.shift { k.shift() } else { k }
    }
    pub fn label(self) -> String {
        format!(
            "{}{}{}",
            if cfg!(target_os = "macos") {
                "⌘"
            } else {
                "Ctrl+"
            },
            if self.shift { "Shift+" } else { "" },
            self.key.to_ascii_uppercase()
        )
    }
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Preferences {
    pub accent: usize,
    pub metrics: bool,
    pub compact: bool,
    pub grid: bool,
    pub compass: bool,
    pub invert: bool,
    pub speed: usize,
    pub fps: u32,
    pub keys: [Binding; 6],
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            accent: 0,
            metrics: true,
            compact: false,
            grid: true,
            compass: true,
            invert: false,
            speed: 1,
            fps: 60,
            keys: Action::ALL.map(Action::binding),
        }
    }
}
impl Preferences {
    pub fn path() -> Option<PathBuf> {
        if std::env::args_os().any(|arg| arg == "--smoke") {
            return None;
        }
        let root = if cfg!(windows) {
            PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
        } else if cfg!(target_os = "macos") {
            PathBuf::from(std::env::var_os("HOME")?).join("Library/Application Support")
        } else if let Some(dir) = std::env::var_os("XDG_CONFIG_HOME") {
            PathBuf::from(dir)
        } else {
            PathBuf::from(std::env::var_os("HOME")?).join(".config")
        };
        Some(root.join("Tileink/Studio/settings.json"))
    }
    pub fn load(path: &Path) -> Result<Self> {
        let settings: Self = serde_json::from_reader(std::fs::File::open(path)?)?;
        settings.validate()?;
        Ok(settings)
    }
    pub fn save(self, path: &Path) -> Result<()> {
        use std::io::Write;
        self.validate()?;
        let dir = path.parent().unwrap_or(Path::new("."));
        std::fs::create_dir_all(dir)?;
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer_pretty(&mut file, &self)?;
        file.flush()?;
        file.persist(path)?;
        Ok(())
    }
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.accent < 3 && self.speed < 3 && matches!(self.fps, 30 | 60 | 120),
            "Invalid preference"
        );
        for (i, key) in self.keys.iter().enumerate() {
            ensure!(key.key.is_ascii_lowercase(), "Use a letter");
            ensure!(
                !self.keys[..i].contains(key) && (key.shift || !matches!(key.key, 'a' | 'd')),
                "Shortcut is already assigned"
            );
        }
        Ok(())
    }
    pub fn sensitivity(self) -> f32 {
        [0.5, 1., 2.][self.speed]
    }
}
#[test]
fn settings_roundtrip_and_invalid_updates_preserve_last_profile() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("prefs/settings.json");
    let mut s = Preferences {
        grid: false,
        accent: 1,
        fps: 30,
        ..Default::default()
    };
    s.keys[5] = Binding {
        key: 'y',
        shift: false,
    };
    s.save(&path)?;
    assert_eq!(Preferences::load(&path)?, s);
    let mut bad = s;
    for key in ['a', 'd'] {
        bad.keys[2] = Binding { key, shift: false };
        assert!(bad.validate().is_err());
        bad.keys[2].shift = true;
        assert!(bad.validate().is_ok());
    }
    bad.keys[2] = bad.keys[3];
    assert!(bad.save(&path).is_err());
    bad = s;
    bad.fps = 0;
    assert!(bad.save(&path).is_err());
    assert_eq!(Preferences::load(&path)?, s);
    Ok(())
}
