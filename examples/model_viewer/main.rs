//! Run with --no-blur to disable the glass overlay or --frames N to change
//! the turntable duration. Only the final screenshot requests a pixel readback
//! unless --capture explicitly requests an animated PNG of the whole sequence.
#[cfg(tileink_native_runtime)]
#[path = "../common/model.rs"]
mod model;
#[cfg(tileink_native_runtime)]
mod viewer;

#[cfg(tileink_native_runtime)]
fn main() -> model::DemoResult {
    viewer::run()
}
#[cfg(not(tileink_native_runtime))]
fn main() -> Result<(), &'static str> {
    Err("indexed viewport requires a native backend")
}
