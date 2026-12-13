//! Measure repeated geometry while the camera pans across a field of objects.
#[cfg(tileink_native_runtime)]
#[path = "../common/device.rs"]
mod device;
#[cfg(tileink_native_runtime)]
#[path = "../common/sphere.rs"]
mod geometry;
#[cfg(tileink_native_runtime)]
mod metrics;
#[cfg(tileink_native_runtime)]
mod stress;
#[cfg(tileink_native_runtime)]
mod workload;
#[cfg(tileink_native_runtime)]
fn main() -> device::DemoResult {
    workload::run()
}
#[cfg(not(tileink_native_runtime))]
fn main() -> Result<(), &'static str> {
    Err("scene scale requires a native device")
}
