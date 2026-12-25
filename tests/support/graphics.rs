use tileink::{NativeBackend, NativeContext, NativeContextOptions, NativeError};

#[cfg(all(windows, feature = "dx12", target_env = "msvc"))]
#[path = "graphics/agility.rs"]
mod agility;

pub fn context() -> Result<NativeContext, NativeError> {
    let validation = std::env::var_os("TILEINK_TEST_VALIDATION").is_some();
    #[cfg(all(windows, feature = "dx12", target_env = "msvc"))]
    if !validation {
        agility::initialize();
    }
    #[cfg(feature = "dx12")]
    if validation {
        // SAFETY: Each integration binary creates its first device here and
        // serializes all tests. No external devices exist in this process.
        unsafe {
            NativeContext::enable_dx12_validation()?;
        }
    }
    let backend = if cfg!(feature = "dx12") {
        NativeBackend::Dx12
    } else if cfg!(feature = "vulkan") {
        NativeBackend::Vulkan
    } else {
        NativeBackend::Metal
    };
    let context = NativeContext::new(
        backend,
        &NativeContextOptions {
            physical_adapter: std::env::var("TILEINK_NATIVE_GPU").ok(),
            validation,
        },
    )?;
    #[cfg(all(windows, feature = "dx12", target_env = "msvc"))]
    if !validation {
        let requested = agility::initialize();
        let loaded = agility::loaded_version();
        eprintln!("DX12 SDK requested={requested} loaded={loaded:?}");
        if requested != 0 && loaded.is_none_or(|v| v < requested) {
            eprintln!("DX12 fallback: check OS support and the host's delay-load link flags");
        }
    }
    Ok(context)
}
