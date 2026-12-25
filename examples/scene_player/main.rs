//! A native player for static snapshots of the evaluated Blender bridge scene.

#[cfg(all(windows, feature = "dx12"))]
#[path = "../reference_trace/agility.rs"]
mod agility;
#[cfg(all(windows, tileink_native_runtime))]
mod app;
#[cfg(all(windows, tileink_native_runtime))]
#[path = "../reference_trace/assets.rs"]
mod assets;
#[cfg(all(windows, tileink_native_runtime))]
#[path = "../reference_trace/blender.rs"]
mod blender;
#[cfg(all(windows, tileink_native_runtime))]
mod controls;
#[cfg(all(windows, tileink_native_runtime))]
mod panel;
#[cfg(all(windows, tileink_native_runtime))]
#[path = "../native_window/platform.rs"]
mod platform;
#[cfg(all(windows, tileink_native_runtime))]
#[path = "../../bevy_tileink/src/surface/mod.rs"]
mod surface;

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

#[cfg(all(windows, tileink_native_runtime))]
fn main() -> Result {
    app::run()
}

#[cfg(not(all(windows, tileink_native_runtime)))]
fn main() -> Result {
    Err("Build scene_player on Windows with DX12 or Vulkan".into())
}
