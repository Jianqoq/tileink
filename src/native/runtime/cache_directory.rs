//! Application-selected runtime cache shared by the device and compiler workers.
use std::{
    io,
    path::{Path, PathBuf},
    sync::OnceLock,
};

// Initialization is explicit so embedded renderers never need to mutate
// the process environment after the host has started worker threads.
static RUNTIME_ROOT: OnceLock<PathBuf> = OnceLock::new();

pub(super) fn configure(root: &Path) -> io::Result<()> {
    select(&RUNTIME_ROOT, root, |key| std::env::var_os(key).is_some())
}

fn select(
    setting: &OnceLock<PathBuf>,
    root: &Path,
    overridden: impl Fn(&str) -> bool,
) -> io::Result<()> {
    if !root.is_absolute() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected an absolute cache directory",
        ));
    }
    if setting.get().is_none() {
        for (name, leaf) in [SHADERS, PIPELINES] {
            if !overridden(name) {
                let directory = root.join(leaf);
                std::fs::create_dir_all(&directory)?;
                // An existing directory can still be read-only. Fail before
                // publishing the root so the host can choose a fallback.
                drop(tempfile::tempfile_in(directory)?);
            }
        }
    }
    if setting.get_or_init(|| root.to_owned()) != root {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "runtime cache already configured",
        ));
    }
    Ok(())
}

const SHADERS: (&str, &str) = ("TILEINK_NATIVE_SHADER_CACHE_DIR", "runtime-shaders");
const PIPELINES: (&str, &str) = ("TILEINK_NATIVE_PIPELINE_CACHE_DIR", "native-pipelines");

fn directory((name, leaf): (&str, &str), fallback: impl FnOnce() -> PathBuf) -> PathBuf {
    std::env::var_os(name)
        .map(PathBuf::from)
        .or_else(|| RUNTIME_ROOT.get().map(|root| root.join(leaf)))
        .unwrap_or_else(fallback)
}

pub(super) fn shader_directory(user_cache: Option<PathBuf>) -> PathBuf {
    directory(SHADERS, || {
        user_cache
            .unwrap_or_else(std::env::temp_dir)
            .join("tileink")
            .join(SHADERS.1)
    })
}

#[test]
fn streaming_cache_root_checks_both_directories_before_publishing() -> io::Result<()> {
    let root = OnceLock::new();
    let temp = tempfile::tempdir()?;
    let folder = temp.path().join("runtime 缓存");
    assert_eq!(
        select(&root, Path::new("relative"), |_| false)
            .unwrap_err()
            .kind(),
        io::ErrorKind::InvalidInput
    );
    let blocked = temp.path().join(PIPELINES.1);
    std::fs::write(&blocked, "keep")?;
    assert!(select(&root, temp.path(), |_| false).is_err());
    assert!(root.get().is_none());
    select(&root, &folder, |_| false)?;
    select(&root, &folder, |_| false)?;
    assert!(folder.join(PIPELINES.1).is_dir() && folder.join(SHADERS.1).is_dir());
    assert_eq!(
        select(&root, temp.path(), |_| false).unwrap_err().kind(),
        io::ErrorKind::AlreadyExists
    );
    let custom = OnceLock::new();
    select(&custom, temp.path(), |key| key == PIPELINES.0)?;
    assert_eq!(std::fs::read_to_string(blocked)?, "keep");
    Ok(())
}

pub(super) fn pipeline_directory() -> PathBuf {
    directory(PIPELINES, || {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/native-pipelines")
    })
}
