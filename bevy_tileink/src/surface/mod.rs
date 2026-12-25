//! Native surface owners shared by the standalone example and Bevy.
//! The caller must keep the source window alive through finish and drop.
use raw_window_handle::HasWindowHandle;
use std::error::Error;
use tileink::{
    NativeContext, NativeRenderTarget, NativeTargetSubmission, NativeTargetUse, NativeTexture,
};
#[cfg(all(target_os = "windows", feature = "dx12"))]
mod dx12;
#[cfg(all(target_os = "macos", feature = "metal"))]
mod metal;
#[cfg(all(target_os = "windows", feature = "vulkan"))]
mod vulkan;
pub type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;
pub trait Host {
    #[cfg(windows)]
    #[allow(dead_code, reason = "Only input-driven hosts request Reflex")]
    fn begin_reflex(
        &mut self,
        size: [u32; 2],
        mode: tileink::native_interop::reflex::Mode,
    ) -> Result;
    #[cfg(windows)]
    #[allow(
        dead_code,
        reason = "Only input-driven hosts mark simulation and rendering"
    )]
    fn reflex(&self) -> Option<&tileink::native_interop::reflex::Reflex>;
    fn preserves_target(&self) -> bool;
    fn context(&self) -> &NativeContext;
    fn acquire(&mut self, size: [u32; 2]) -> Result<NativeTexture>;
    fn target_use<'a>(&self, target: NativeRenderTarget<'a>) -> Result<NativeTargetUse<'a>>;
    fn present(&mut self, submission: NativeTargetSubmission) -> Result;
    fn finish(&mut self) -> Result;
}

pub fn create(
    backend: &str,
    window: &impl HasWindowHandle,
    size: [u32; 2],
    validation: bool,
) -> Result<Box<dyn Host>> {
    let _ = (size, validation);
    Ok(match backend {
        #[cfg(all(target_os = "windows", feature = "dx12"))]
        "dx12" => Box::new(dx12::Host::new(window, size, validation)?),
        #[cfg(all(target_os = "windows", feature = "vulkan"))]
        "vulkan" => Box::new(vulkan::Host::new(window, validation)?),
        #[cfg(all(target_os = "macos", feature = "metal"))]
        "metal" => Box::new(metal::Host::new(window)?),
        _ => return Err("requested native window backend is unavailable".into()),
    })
}
