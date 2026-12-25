//! App-owned DX12 bootstrap. Delay-load d3d12.dll so the loader observes the
//! final exports before it initializes. Never switch runtimes on a live device.
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    path::{Path, PathBuf},
    sync::{
        OnceLock,
        atomic::{AtomicU32, Ordering},
    },
};

// Microsoft.Direct3D.D3D12 1.620.1 retail x64, signed D3D12Core.dll.
// Pin only the tested local package. A broken or unrelated DLL must never
// make the DX12 loader reject the host executable.
const CORE_HASH: [u8; 32] = [
    0xde, 0x33, 0xd6, 0x92, 0x1a, 0xe9, 0x28, 0x4f, 0x78, 0x96, 0x82, 0x47, 0x57, 0x93, 0x20, 0x70,
    0x51, 0xe1, 0x29, 0xf6, 0x7e, 0x30, 0x5d, 0xda, 0x9a, 0xd0, 0x6d, 0x57, 0x48, 0xfb, 0x83, 0x24,
];
const CORE: &str = "Tileink.D3D12.620/D3D12Core.dll";
#[unsafe(no_mangle)]
pub static D3D12SDKVersion: AtomicU32 = AtomicU32::new(0);
#[unsafe(no_mangle)]
pub static D3D12SDKPath: &[u8; b".\\Tileink.D3D12.620\\\0".len()] = b".\\Tileink.D3D12.620\\\0";

fn verified(path: &Path) -> Option<Vec<u8>> {
    if fs::metadata(path).ok()?.len() != 4_873_520 {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    (<[u8; 32]>::from(Sha256::digest(&bytes)) == CORE_HASH).then_some(bytes)
}

fn stage(dir: &Path, cache: Option<PathBuf>) -> bool {
    use std::io::Write;
    let core = dir.join(CORE);
    if !core.exists()
        && let Some(cache) = cache.filter(|path| path.is_absolute())
        && let Some(bytes) = verified(&cache.join("tileink/toolchains").join(CORE))
        && let Some(folder) = core.parent()
        && fs::create_dir_all(folder).is_ok()
        && let Ok(mut temp) = tempfile::NamedTempFile::new_in(folder)
        && temp.write_all(&bytes).is_ok()
    {
        // Never overwrite a local installation. A concurrent process can win.
        let _ = temp.persist_noclobber(&core);
    }
    verified(&core).is_some()
}

pub(crate) fn initialize() -> u32 {
    static VERSION: OnceLock<u32> = OnceLock::new();
    *VERSION.get_or_init(|| {
        let requested = cfg!(target_arch = "x86_64")
            && env::var_os("TILEINK_DX12_SYSTEM_RUNTIME").as_deref() != Some("1".as_ref());
        let ready = requested
            && env::current_exe()
                .ok()
                .and_then(|exe| exe.parent().map(Path::to_owned))
                .is_some_and(|dir| stage(&dir, env::var_os("LOCALAPPDATA").map(PathBuf::from)));
        let version = if ready { 620 } else { 0 };
        if !ready {
            eprintln!("DX12: using system runtime (Agility 1.620.1 unavailable or disabled)");
        }
        D3D12SDKVersion.store(version, Ordering::Release);
        version
    })
}

/// Read the loaded runtime's exported version, not the EXE's request.
/// The D3D12 import remains loaded until this process exits.
pub(crate) fn loaded_version() -> Option<u32> {
    use windows::{
        Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress},
        core::{s, w},
    };
    // SAFETY: D3D12Core exports D3D12SDKVersion as a UINT. Read the data
    // after creating the device. Never call the export as a function.
    unsafe {
        let core = GetModuleHandleW(w!("D3D12Core.dll")).ok()?;
        let version = GetProcAddress(core, s!("D3D12SDKVersion"))?;
        Some((version as *const u32).read())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dx12_has_startup_exports_without_feature_flag() -> windows::core::Result<()> {
        use windows::{
            Win32::{
                Graphics::{
                    Direct3D::D3D_FEATURE_LEVEL_11_0,
                    Direct3D12::{D3D12CreateDevice, ID3D12Device},
                },
                System::LibraryLoader::{GetModuleHandleW, GetProcAddress},
            },
            core::s,
        };
        // SAFETY: Only inspect the current executable's exported symbols.
        unsafe {
            let exe = GetModuleHandleW(None)?;
            assert!(GetProcAddress(exe, s!("D3D12SDKVersion")).is_some());
            assert!(GetProcAddress(exe, s!("D3D12SDKPath")).is_some());
        }
        // A GPU runner may additionally require an actual 620-or-newer core.
        if env::var_os("TILEINK_TEST_AGILITY").is_some() {
            assert_eq!(initialize(), 620);
            let mut device: Option<ID3D12Device> = None;
            // SAFETY: Use the default adapter and a live COM output slot.
            unsafe { D3D12CreateDevice(None, D3D_FEATURE_LEVEL_11_0, &raw mut device)? };
            assert!(loaded_version().is_some_and(|sdk| sdk >= 620));
        }
        Ok(())
    }

    #[test]
    fn missing_or_damaged_runtime_preserves_system_fallback() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().to_owned();
        assert!(!stage(&dir, None));
        let path = dir.join(CORE);
        fs::create_dir(path.parent().unwrap()).unwrap();
        fs::write(&path, b"partial").unwrap();
        assert!(!stage(&dir, Some(dir.clone())));
        assert_eq!(fs::read(&path).unwrap(), b"partial");
    }
}

// Export the two data symbols only from the executables that opt in.
// Restricting the directives to this object leaves unrelated examples and
// third-party hosts in control of their own process-wide D3D12 runtime.
#[cfg(target_env = "msvc")]
#[used]
#[unsafe(link_section = ".drectve")]
static EXPORTS: [u8; b" /EXPORT:D3D12SDKVersion,DATA /EXPORT:D3D12SDKPath,DATA ".len()] =
    *b" /EXPORT:D3D12SDKVersion,DATA /EXPORT:D3D12SDKPath,DATA ";
