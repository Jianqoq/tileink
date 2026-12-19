//! Trace the exact evaluated triangles and camera exported from Blender.
//! Outputs linear, top-left, little-endian RGB32F, never display-encoded RGB.
// The Windows packaging script exports both symbols only when it also
// deploys the matching Agility runtime. Ordinary builds use the system SDK.
#[cfg(all(windows, feature = "dx12"))]
#[unsafe(no_mangle)]
pub static D3D12SDKVersion: u32 = 620;
#[cfg(all(windows, feature = "dx12"))]
#[unsafe(no_mangle)]
pub static D3D12SDKPath: &[u8; b".\\Tileink.D3D12.620\\\0".len()] = b".\\Tileink.D3D12.620\\\0";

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
