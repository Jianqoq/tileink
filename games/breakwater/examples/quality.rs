//! Produce synchronized lossless replays for scripts/image_quality.py.
#[path = "../../../tests/support/quality_capture.rs"]
mod replay;
fn main() -> Result<(), Box<dyn std::error::Error>> {
    replay::capture::<breakwater::Game>(env!("CARGO_MANIFEST_DIR"))
}
