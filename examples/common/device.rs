//! Honor the same adapter pin for all native 3D examples and measurements.
use tileink::{NativeBackend, NativeContext, NativeContextOptions};

pub type DemoResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

pub fn context() -> DemoResult<NativeContext> {
    let backend = if cfg!(feature = "dx12") {
        NativeBackend::Dx12
    } else if cfg!(feature = "metal") {
        NativeBackend::Metal
    } else {
        NativeBackend::Vulkan
    };
    Ok(NativeContext::new(
        backend,
        &NativeContextOptions {
            physical_adapter: std::env::var("TILEINK_NATIVE_GPU").ok(),
            validation: false,
        },
    )?)
}
