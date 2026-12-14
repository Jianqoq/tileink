//! Checkpoints store stable authored IDs, never Bevy entity handles or live
//! transforms. A completed first route continues at the next trailhead.
use super::*;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

/// Override before startup for a separate profile or an in-memory session.
#[derive(Resource)]
pub struct SaveSlot(pub Option<PathBuf>);
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Checkpoint {
    pub night: bool,
    pub island: u32,
    pub taken: BTreeSet<u32>,
    pub health: u8,
    pub falls: u32,
    pub millis: u64,
}
impl Default for Checkpoint {
    fn default() -> Self {
        Self {
            night: false,
            island: 0,
            taken: BTreeSet::new(),
            health: combat::HEALTH,
            falls: 0,
            millis: 0,
        }
    }
}
#[derive(Resource, Serialize, Deserialize)]
pub(super) struct Profile {
    version: u32,
    pub resume: Option<Checkpoint>,
    pub best: [Option<u64>; 2],
    #[serde(default)]
    pub shadows: Option<quality::Shadows>,
    #[serde(skip)]
    pub failed: bool,
}
impl Default for Profile {
    fn default() -> Self {
        Self {
            version: 1,
            resume: None,
            best: [None; 2],
            shadows: None,
            failed: false,
        }
    }
}
impl Profile {
    fn read(path: &Path) -> anyhow::Result<Self> {
        let file = std::fs::File::open(path)?;
        anyhow::ensure!(file.metadata()?.len() <= 2 << 20, "oversized profile");
        let data: Self = serde_json::from_reader(std::io::BufReader::new(file))?;
        anyhow::ensure!(
            data.version == 1
                && data
                    .resume
                    .as_ref()
                    .is_none_or(|c| (1..=combat::HEALTH).contains(&c.health)
                        && c.taken.len() <= 100_000
                        && c.falls < u32::MAX
                        && c.millis < 864_000_000),
            "invalid checkpoint"
        );
        Ok(data)
    }
    fn write(&self, path: &Path) -> anyhow::Result<()> {
        let folder = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        std::fs::create_dir_all(folder)?;
        let mut file = tempfile::NamedTempFile::new_in(folder)?;
        serde_json::to_writer(&mut file, self)?;
        file.as_file().sync_all()?;
        file.persist(path)?;
        Ok(())
    }
}
fn default_path() -> Option<PathBuf> {
    if std::env::args_os().any(|a| a == "--smoke" || a == "--game-smoke") {
        return None;
    }
    let folder = std::env::var_os("LOCALAPPDATA")
        .or_else(|| std::env::var_os("XDG_DATA_HOME"))
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))?;
    Some(
        folder
            .join("Tileink")
            .join("Cloudstep")
            .join("progress.json"),
    )
}
pub(super) fn load(w: &mut World) {
    if !w.contains_resource::<SaveSlot>() {
        let slot = if w.contains_resource::<Silent>() {
            None
        } else {
            default_path()
        };
        w.insert_resource(SaveSlot(slot));
    }
    let mut profile = Profile::default();
    if let Some(path) = &w.resource::<SaveSlot>().0
        && path.exists()
    {
        match Profile::read(path) {
            Ok(data) => profile = data,
            Err(error) => {
                // Do not overwrite an unreadable or newer save with a fresh run.
                eprintln!("Cloudstep progress disabled for this session: {error}");
                w.insert_resource(SaveSlot(None));
                profile.failed = true;
            }
        }
    }
    if profile.resume.as_ref().is_some_and(|c| c.night) && !w.resource::<Run>().has_night {
        profile.resume = None;
    }
    w.insert_resource(profile);
}
#[derive(PartialEq)]
pub(super) struct Stamp(
    bool,
    u32,
    usize,
    usize,
    u8,
    u32,
    Screen,
    Option<quality::Shadows>,
);

type Objective = Or<(With<Prism>, With<Guard>)>;

pub(super) fn capture(
    run: Res<Run>,
    input: Res<Controls>,
    slot: Res<SaveSlot>,
    mut profile: ResMut<Profile>,
    nodes: Query<&SceneObject, Objective>,
    mut last: Local<Option<Stamp>>,
) {
    if input.transition.is_some() || matches!(run.screen, Screen::Title | Screen::Down) {
        return;
    }
    let stamp = Stamp(
        run.night,
        run.checkpoint_id,
        run.count,
        run.cleared,
        run.health,
        run.falls,
        run.screen,
        profile.shadows,
    );
    if last.as_ref() == Some(&stamp) {
        return;
    }
    *last = Some(stamp);
    let millis = (run.elapsed * 1000.).round() as u64;
    if run.screen == Screen::Summit {
        let best = &mut profile.best[usize::from(run.night)];
        *best = Some(best.map_or(millis, |previous| previous.min(millis)));
        profile.resume = (run.has_night && !run.night).then(|| Checkpoint {
            night: true,
            ..Default::default()
        });
    } else {
        profile.resume = Some(Checkpoint {
            night: run.night,
            island: run.checkpoint_id,
            health: run.health,
            falls: run.falls,
            millis,
            taken: nodes.iter().filter(|n| !n.visible).map(|n| n.id).collect(),
        });
    }
    if let Some(path) = &slot.0 {
        profile.failed = match profile.write(path) {
            Ok(()) => false,
            Err(e) => {
                eprintln!("Cloudstep save failed: {e}");
                true
            }
        };
    }
}
#[test]
fn saves_replace_atomically_and_reject_corrupt_or_unknown_data() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("save/game.json");
    let mut p = Profile::default();
    p.write(&path)?;
    p.best[1] = Some(12345);
    p.write(&path)?;
    assert_eq!(Profile::read(&path)?.best[1], Some(12345));
    p.version = 2;
    p.write(&path)?;
    assert!(Profile::read(&path).is_err());
    p.version = 1;
    p.resume = Some(Checkpoint {
        health: 0,
        ..Default::default()
    });
    p.write(&path)?;
    assert!(Profile::read(&path).is_err());
    std::fs::write(&path, b"{")?;
    assert!(Profile::read(&path).is_err());
    Ok(())
}
