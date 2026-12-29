//! Hybrid lighting for the same PBR meshes and emitters as Path.
use super::{Light, LightKind, Result, invalid};
use crate::scene3d::pbr;
pub(super) mod software;
mod tree;
pub(in crate::native::scene3d) use software::Source;
mod filters;
mod settings;
pub use crate::native::runtime::reconstruction::nrd_sdk::tuning::*;
pub use filters::*;
pub use settings::*;

use super::{GpuEnvironment, SamplingDevice};
use crate::scene3d::{Mat4, SceneFrame, View};
use crate::{NativeContext, NativeTexture};
use std::rc::Weak;

/// What actually ran. A surface that cannot be rasterized with exact primitive
/// ownership can use a camera query while retaining hybrid lighting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Report {
    pub intersection: Intersection,
    pub rasterized: bool,
    /// Internal shading and output dimensions, in pixels.
    pub shading_size: [u32; 2],
    pub output_size: [u32; 2],
    /// Whether this device and runtime can build opacity micromaps.
    pub opacity_micromaps_supported: bool,
    /// Triangles with an attached micromap. Counts each shared BLAS once,
    /// not the number of visible placements or rays that skipped an alpha test.
    pub opacity_mapped_triangles: u64,
    pub history_valid: bool,
    pub frame: u32,
    pub shadows: Denoiser,
    pub specular: Denoiser,
    /// Active filter for reservoir-sampled diffuse lighting.
    pub diffuse: Denoiser,
    pub anti_aliasing: AntiAliasing,
    /// Active upscaler provider (major, minor, patch). Absent for other
    /// modes and when the provider does not identify its version.
    pub fsr_version: Option<[u32; 3]>,
}

/// Public entry point at the empty hybrid checkpoint. See
/// docs/native/hybrid-rebuild.md for the scope of this branch.
pub struct Renderer {
    device: SamplingDevice,
    environment: Option<GpuEnvironment>,
}

#[derive(Clone, Copy)]
pub(super) enum World<'a> {
    Device(&'a super::QueryView),
    Compute(&'a software::Scene),
}
impl<'a> World<'a> {
    pub(super) fn bound(self) -> &'a dyn super::TraceScene {
        match self {
            Self::Device(v) => v,
            Self::Compute(v) => v,
        }
    }
    const fn parent(self) -> Option<&'a Weak<()>> {
        match self {
            Self::Device(v) => v.geometry_parent.as_ref(),
            Self::Compute(v) => v.parent.as_ref(),
        }
    }
    pub(super) fn triangles(self) -> u64 {
        match self {
            Self::Device(v) => v.triangle_count(),
            Self::Compute(v) => v.triangles,
        }
    }
}

impl Renderer {
    #[must_use]
    pub fn new(ctx: &NativeContext) -> Self {
        Self {
            device: SamplingDevice::new(ctx),
            environment: None,
        }
    }

    /// # Errors
    /// Reject environments owned by another device.
    pub fn set_environment(&mut self, environment: Option<GpuEnvironment>) -> Result<()> {
        if environment
            .as_ref()
            .is_some_and(|e| !e.on_device(&self.device.context))
        {
            return Err(invalid("foreign hybrid environment"));
        }
        self.environment = environment;
        Ok(())
    }

    pub fn reset(&mut self) {}

    #[must_use]
    pub const fn report(&self) -> Option<Report> {
        None
    }

    #[must_use]
    pub fn linear(&self) -> Option<&NativeTexture> {
        None
    }

    /// # Errors
    /// This checkpoint deliberately contains no hybrid rendering path.
    pub fn render(
        &mut self,
        _scene: &pbr::Scene<'_>,
        _target: &NativeTexture,
        _view: View,
        _settings: impl std::borrow::Borrow<Settings>,
        _lamps: &[Light],
    ) -> Result<SceneFrame> {
        Err(invalid(
            "hybrid rendering is unavailable at the empty rebuild checkpoint",
        ))
    }
}
