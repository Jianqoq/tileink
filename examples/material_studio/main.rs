//! A fixed lighting reference. Vary exposure, shadowing and the
//! environment independently to isolate each contribution.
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
