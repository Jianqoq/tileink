//! Host-owned swapchains and native Tileink rendering; no CPU pixel round trip.
#[cfg(any(
    all(target_os = "windows", any(feature = "dx12", feature = "vulkan")),
    all(target_os = "macos", feature = "metal")
))]
#[path = "app.rs"]
mod app;
#[cfg(any(
    all(target_os = "windows", any(feature = "dx12", feature = "vulkan")),
    all(target_os = "macos", feature = "metal")
))]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    app::run()
}
#[cfg(not(any(
    all(target_os = "windows", any(feature = "dx12", feature = "vulkan")),
    all(target_os = "macos", feature = "metal")
)))]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    Err("This example requires --no-default-features --features metal on macOS, or dx12/vulkan on Windows.".into())
}

#[cfg(any(
    all(target_os = "windows", any(feature = "dx12", feature = "vulkan")),
    all(target_os = "macos", feature = "metal")
))]
mod platform;
#[cfg(any(
    all(target_os = "windows", any(feature = "dx12", feature = "vulkan")),
    all(target_os = "macos", feature = "metal")
))]
#[path = "../../bevy_tileink/src/surface/mod.rs"]
mod surface;
