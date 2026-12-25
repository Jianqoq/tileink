//! Trace the exact evaluated triangles and camera exported from Blender.
//! Outputs linear, top-left, little-endian RGB32F, never display-encoded RGB.
#[cfg(all(windows, feature = "dx12"))]
mod agility;

#[cfg(any(feature = "dx12", feature = "vulkan"))]
#[path = "../../tests/support/graphics.rs"]
mod graphics;
#[cfg(any(feature = "dx12", feature = "vulkan"))]
mod render;
#[cfg(any(feature = "dx12", feature = "vulkan"))]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    render::run()
}
#[cfg(not(any(feature = "dx12", feature = "vulkan")))]
fn main() {
    panic!("requires dx12 or vulkan")
}
