//! RTXDI remains external to Tileink. Only GI programs request its headers.
use sha2::{Digest, Sha256};
use std::{env, fs, io, path::Path, sync::OnceLock};

pub(super) struct Headers {
    pub path: String,
    pub content: String,
}

pub(super) fn load() -> io::Result<&'static Headers> {
    static HEADERS: OnceLock<Result<Headers, String>> = OnceLock::new();
    HEADERS
        .get_or_init(|| discover().map_err(|e| e.to_string()))
        .as_ref()
        .map_err(|e| io::Error::other(e.clone()))
}

fn discover() -> io::Result<Headers> {
    let include = env::var_os("TILEINK_RTXDI_INCLUDE").ok_or_else(|| {
        io::Error::other("set TILEINK_RTXDI_INCLUDE to the RTXDI SDK Include directory")
    })?;
    let include = Path::new(&include);
    let library = include.join("Rtxdi");
    if !include.is_absolute() || !library.join("GI/SpatioTemporalResampling.hlsli").is_file() {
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
