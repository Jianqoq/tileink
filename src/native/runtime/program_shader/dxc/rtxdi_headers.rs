//! RTXDI remains external to Tileink. Only GI programs request its headers.
use sha2::{Digest, Sha256};
use std::{
    env, fs, io,
    path::{Path, PathBuf},
    sync::OnceLock,
};

pub(super) struct Headers {
    pub path: String,
    pub content: String,
}

static HEADERS: OnceLock<Result<Headers, String>> = OnceLock::new();
static HOST_INCLUDE: OnceLock<PathBuf> = OnceLock::new();

pub(super) fn set_include(path: &Path) -> bool {
    env::var_os("TILEINK_RTXDI_INCLUDE").is_none()
        && HEADERS.get().is_none()
        && valid_include(path)
        && HOST_INCLUDE.set(path.to_owned()).is_ok()
}

pub(super) fn load() -> io::Result<&'static Headers> {
    HEADERS
        .get_or_init(|| discover().map_err(|e| e.to_string()))
        .as_ref()
        .map_err(|e| io::Error::other(e.clone()))
}

fn discover() -> io::Result<Headers> {
    let explicit = env::var_os("TILEINK_RTXDI_INCLUDE");
    let include = explicit
        .as_deref()
        .map(Path::new)
        .or_else(|| HOST_INCLUDE.get().map(PathBuf::as_path))
        .ok_or_else(|| {
            io::Error::other("set TILEINK_RTXDI_INCLUDE to the RTXDI SDK Include directory")
        })?;
    let library = include.join("Rtxdi");
    if !valid_include(include) {
        return Err(io::Error::other("invalid RTXDI Include directory"));
    }
    let path = include
        .to_str()
        .ok_or_else(|| io::Error::other("RTXDI Include directory must be UTF-8"))?;
    let mut hash = Sha256::new();
    fingerprint(&library, include, &mut hash)?;
    Ok(Headers {
        path: path.to_owned(),
        content: crate::hex::encode(&hash.finalize()),
    })
}

fn valid_include(include: &Path) -> bool {
    include.is_absolute()
        && include
            .join("Rtxdi/GI/SpatioTemporalResampling.hlsli")
            .is_file()
}

fn fingerprint(dir: &Path, root: &Path, hash: &mut Sha256) -> io::Result<()> {
    let mut children = fs::read_dir(dir)?.collect::<io::Result<Vec<_>>>()?;
    children.sort_by_key(fs::DirEntry::file_name);
    for entry in children {
        let ty = entry.file_type()?;
        let path = entry.path();
        if ty.is_dir() {
            fingerprint(&path, root, hash)?;
        } else if ty.is_file()
            && matches!(
                path.extension().and_then(|suffix| suffix.to_str()),
                Some("h" | "hlsli")
            )
        {
            let name = path
                .strip_prefix(root)
                .map_err(io::Error::other)?
                .to_string_lossy();
            let bytes = fs::read(&path)?;
            hash.update((name.len() as u64).to_le_bytes());
            hash.update(name.as_bytes());
            hash.update((bytes.len() as u64).to_le_bytes());
            hash.update(bytes);
        }
    }
    Ok(())
}
