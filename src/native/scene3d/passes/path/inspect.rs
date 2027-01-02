//! Path frame diagnostic pass. Given an input plane and raw radiance, the
//! pass generates scene-linear inspection data and optionally a data preview.
use crate::scene3d::passes::dispatch;
use crate::scene3d::{
    invalid,
    passes::{Result, display},
};
use crate::{
    NativeContext, NativeShaderBatch, NativeSubmission, NativeTexture, ShaderBindingKind as B,
    ShaderPipeline, ShaderResource, ShaderResourceKind as R, ShaderTextureFormat as F,
};
use std::time::Instant;

/// Current-frame layers in native resolution. Light layers are before RR.
/// Depth and motion preserve the SDK's device Z and normalized UV units.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(any(feature = "dx12", feature = "vulkan"), derive(serde::Serialize))]
pub enum RayView {
    #[default]
    Beauty,
    Raw,
    Direct,
    Indirect,
    Emission,
    Diffuse,
    Reflection,
    Transmission,
    RrInput,
    RrFiltered,
    DiffuseAlbedo,
    SpecularAlbedo,
    Normal,
    Roughness,
    Depth,
    Motion,
    ReflectionMotion,
}

impl RayView {
    /// These views record scattering events in a separate shader variant.
    #[must_use]
    pub const fn needs_light_layers(self) -> bool {
        matches!(
            self,
            Self::Direct
                | Self::Indirect
                | Self::Emission
                | Self::Diffuse
                | Self::Reflection
                | Self::Transmission
        )
    }
    #[must_use]
    pub const fn needs_rr(self) -> bool {
        self.rr_plane().is_some()
    }
    pub(in crate::native::scene3d) const fn rr_plane(self) -> Option<usize> {
        Some(match self {
            Self::Motion => 0,
            Self::Normal | Self::Roughness => 1,
            Self::Depth => 2,
            Self::DiffuseAlbedo => 3,
            Self::SpecularAlbedo => 4,
            Self::RrInput => 5,
            Self::ReflectionMotion => 6,
            Self::RrFiltered => 7,
            _ => return None,
        })
    }
    pub(in crate::native::scene3d) const fn data(self) -> bool {
        self.needs_rr() && !matches!(self, Self::RrInput | Self::RrFiltered)
    }
}

pub struct Probe {
    pub view: RayView,
    pub image: NativeTexture,
    pipeline: ShaderPipeline,
}
impl Probe {
    /// Allocate resources for one diagnostic view.
    ///
    /// # Errors
    /// Returns a shader pipeline or output allocation error.
    pub fn new(ctx: &NativeContext, [w, h]: [u32; 2], view: RayView) -> Result<Self> {
        let format = view.rr_plane().map_or(F::Rgba32Float, |i| {
            crate::native::runtime::reconstruction::RTXPT_FORMATS[i]
        });
        let mut args = vec![
            ("raw", B::Texture, 0),
            ("source", B::Texture, 1),
            ("result", B::WriteTexture(F::Rgba32Float), 2),
        ];
        let mut formats = vec![F::Rgba32Float, format, F::Rgba32Float];
        if view.data() {
            args.push(("preview", B::WriteTexture(F::Rgba8Unorm), 3));
            formats.push(F::Rgba8Unorm);
        }
        let mut source = format!(
            "#define VIEW_{view:?} 1\n#define DATA_PREVIEW {}\n",
            u8::from(view.data())
        );
        source.push_str(include_str!(
            "../../../../shaders/sampling/scene/inspect.hlsl"
        ));
        let pass = display::pass(source, [8, 8, 1], [w.div_ceil(8), h.div_ceil(8), 1], &args)?;
        let resources = formats
            .into_iter()
            .enumerate()
            .map(|(index, f)| ShaderResource::External {
                index,
                kind: R::Texture(f),
            })
            .collect();
        let pipeline =
            ShaderPipeline::new(resources, vec![pass]).map_err(|e| invalid(&e.to_string()))?;
        Ok(Self {
            view,
            image: ctx.create_texture_format([w, h], 1, false, F::Rgba32Float)?,
            pipeline,
        })
    }

    /// Record and submit this diagnostic pass.
    ///
    /// # Errors
    /// Returns a resource binding or submission error.
    pub fn submit(
        &self,
        ctx: &NativeContext,
        raw: &NativeTexture,
        input: &NativeTexture,
        target: &NativeTexture,
        jobs: &mut Vec<NativeSubmission>,
    ) -> Result<()> {
        let start = Instant::now();
        let mut b = NativeShaderBatch::new(ctx);
        let mut args = vec![
            b.import_texture(raw)?,
            b.import_texture(input)?,
            b.overwrite_texture(&self.image)?,
        ];
        if self.view.data() {
            args.push(b.overwrite_texture(target)?);
        }
        dispatch(&mut b, &self.pipeline, &args)?;
        jobs.push(b.submit()?.measured("Ray display", start, 0));
        Ok(())
    }
}
