use tileink::{NativeBackend, NativeContext, NativeContextOptions, NativeError};

pub fn context() -> Result<NativeContext, NativeError> {
    let validation = std::env::var_os("TILEINK_TEST_VALIDATION").is_some();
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
    NativeContext::new(
        backend,
        &NativeContextOptions {
            physical_adapter: std::env::var("TILEINK_NATIVE_GPU").ok(),
            validation,
        },
    )
}
