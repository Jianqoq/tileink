//! On Windows an executing image cannot be replaced by Cargo. Run an
//! independent copy and keep the Cargo artifact free for the next edit.
use anyhow::Result;
use std::{
    ffi::OsString,
    path::Path,
    process::{Child, Command},
};

#[cfg(windows)]
const FOLDER: &str = ".tileink-editors";

pub(crate) fn spawn(
    exe: &Path,
    root: &Path,
    args: impl IntoIterator<Item = OsString>,
) -> Result<Child> {
    #[cfg(windows)]
    let (_lock, exe) = stage(exe)?;
    Ok(Command::new(exe).current_dir(root).args(args).spawn()?)
}

#[cfg(windows)]
fn stage(exe: &Path) -> Result<(std::fs::File, std::path::PathBuf)> {
    use anyhow::Context;
    use std::fs::{self, File};
    let dir = exe
        .parent()
        .context("missing editor directory")?
        .join(FOLDER);
    fs::create_dir_all(&dir)?;
    // Serialize selection through CreateProcess. Replace idle slots atomically,
    // never truncate an executable that another session is using.
    let lock = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("launch.lock"))?;
    lock.lock()?;
    let mut tmp = tempfile::NamedTempFile::new_in(&dir)?;
    std::io::copy(&mut File::open(exe)?, tmp.as_file_mut())?;
    let mut copy = tmp.into_temp_path();
    for index in 0.. {
        let slot = dir.join(format!("{index}.exe"));
        match copy.persist(&slot) {
            Ok(()) => return Ok((lock, slot)),
            Err(e) if slot.is_file() && matches!(e.error.raw_os_error(), Some(5 | 32)) => {
                copy = e.path
            }
            Err(e) => return Err(e.error.into()),
        }
    }
    unreachable!()
}

#[cfg(windows)]
pub(crate) fn bootstrap(root: &Path) -> Result<bool> {
    let exe = std::env::current_exe()?;
    if exe
        .parent()
        .and_then(Path::file_name)
        .is_some_and(|n| n == FOLDER)
    {
        return Ok(false);
    }
    // Covers manual cargo run. Build and open and subsequent handoffs
    // already use spawn directly and can monitor the real editor process.
    let mut child = spawn(&exe, root, std::env::args_os().skip(1))?;
    if std::env::args_os().any(|a| a == "--smoke") {
        anyhow::ensure!(child.wait()?.success(), "project editor smoke test failed");
    }
    Ok(true)
}

#[cfg(all(windows, test))]
#[test]
fn launching_an_editor_leaves_the_cargo_binary_replaceable() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("editor.exe");
    std::fs::copy(std::env::current_exe()?, &path)?;
    let mut child = spawn(&path, dir.path(), ["--list".into()])?;
    let replace = std::fs::write(&path, b"next build");
    assert!(child.wait()?.success());
    replace?;
    assert!(dir.path().join(FOLDER).join("0.exe").is_file());
    Ok(())
}
