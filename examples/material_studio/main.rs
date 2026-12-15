//! Fixed base-color reference for the unlit viewport.
#[cfg(tileink_native_runtime)]
#[path = "../common/device.rs"]
mod device;
#[cfg(tileink_native_runtime)]
mod studio;
#[cfg(tileink_native_runtime)]
fn main() -> device::DemoResult {
    studio::run()
}
#[cfg(not(tileink_native_runtime))]
fn main() -> Result<(), &'static str> {
    Err("material studio requires a native graphics device")
}
