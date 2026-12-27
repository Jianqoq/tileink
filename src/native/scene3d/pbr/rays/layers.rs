//! Optional viewport inspection. The beauty path never constructs a probe.
use super::{NativeContext, NativeSubmission, NativeTexture, Renderer3D, Result, output};
use crate::{
    NativeShaderBatch, ShaderBindingKind as B, ShaderPipeline, ShaderResource,
    ShaderResourceKind as R, ShaderTextureFormat as F,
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
    pub(super) const fn data(self) -> bool {
        self.needs_rr() && !matches!(self, Self::RrInput | Self::RrFiltered)
    }
}

impl Renderer3D {
    /// Select the next preview. This does not reset the camera or RR.
    /// Guide views require RR. Light layers require full-rate stratified Path
    /// with radiance caches and extra branches disabled.
    pub fn set_ray_view(&mut self, view: RayView) {
        if self.ray_view == view {
            return;
        }
        self.ray_view = view;
        if let Some(v) = &mut self.rays {
            v.view = view;
            v.probe = None;
            v.transport.set_layers(view.needs_light_layers());
        }
    }
    /// Synchronously copy a layer from the same frame, with its SDR preview.
    /// No paths are traced and no filter history is advanced. Use after the
    /// current frame retires and before submitting another frame or changing views.
    /// # Errors
    /// A light layer requires capture on that frame. RR planes need RR.
    pub fn capture_ray_view(&self, view: RayView) -> Result<(NativeTexture, Vec<[f32; 4]>)> {
        let v = self
            .rays
            .as_ref()
            .filter(|v| v.ready)
            .ok_or_else(|| super::invalid("no submitted frame"))?;
        let [w, h] = v.size;
        let ctx = &self.context;
        let preview = ctx.create_texture(w, h)?;
        let raw = self
            .ray_transport_output()
            .ok_or_else(|| super::invalid("missing path color"))?;
        let probe;
        let color = match view {
            RayView::Beauty => self
                .ray_output()
                .ok_or_else(|| super::invalid("missing final color"))?,
            RayView::Raw if v.film.input == v.size => raw,
            _ => {
                let input = source(view, &v.transport, &v.plugins)?;
                probe = Probe::new(ctx, v.size, view)?;
                for job in
                    super::record_passes(|jobs| probe.submit(ctx, raw, input, &preview, jobs))?
                {
                    job.wait()?;
                }
                &probe.image
            }
        };
        if !view.data() {
            for job in super::record_passes(|jobs| {
                output::submit(
                    &v.display,
                    ctx,
                    color,
                    v.settings.exposure,
                    &preview,
                    jobs,
                    false,
                )
            })? {
                job.wait()?;
            }
        }
        Ok((preview, super::SamplingDevice::new(ctx).read_f32(color)?))
    }
    /// Last successfully drawn view and its untonemapped RGBA32F values.
    /// The display-only mapping of normals, motion and depth is not exported.
    #[must_use]
    pub fn ray_view_output(&self) -> Option<(RayView, &NativeTexture)> {
        let v = self.rays.as_ref().filter(|v| v.ready)?;
        let image = match v.view {
            RayView::Beauty => self.ray_output()?,
            RayView::Raw => self.ray_transport_output()?,
            _ => &v.probe.as_ref()?.image,
        };
        Some((v.view, image))
    }
}

pub(super) fn source<'a>(
    view: RayView,
    transport: &'a super::GpuTransport,
    plugins: &'a super::Chain,
) -> Result<&'a NativeTexture> {
    if view == RayView::Raw {
        transport
            .output()
            .ok_or_else(|| super::invalid("missing raw lighting"))
    } else if view.needs_light_layers() {
        transport
            .layers()
            .ok_or_else(|| super::invalid("choose a light layer before capturing the frame"))
    } else {
        plugins
            .diagnostic_input(view)
            .ok_or_else(|| super::invalid("selected input requires active ray reconstruction"))
    }
}

pub(super) struct Probe {
    pub view: RayView,
    pub image: NativeTexture,
    pipeline: ShaderPipeline,
}
impl Probe {
    pub(super) fn new(ctx: &NativeContext, [w, h]: [u32; 2], view: RayView) -> Result<Self> {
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
        let pass = output::pass(source, [8, 8, 1], [w.div_ceil(8), h.div_ceil(8), 1], &args)?;
        let resources = formats
            .into_iter()
            .enumerate()
            .map(|(index, f)| ShaderResource::External {
                index,
                kind: R::Texture(f),
            })
            .collect();
        let pipeline = ShaderPipeline::new(resources, vec![pass])
            .map_err(|e| super::invalid(&e.to_string()))?;
        Ok(Self {
            view,
            image: ctx.create_texture_format([w, h], 1, false, F::Rgba32Float)?,
            pipeline,
        })
    }

    pub(super) fn submit(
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
        b.record(&self.pipeline, &args)?;
        jobs.push(b.submit()?.measured("Ray display", start, 0));
        Ok(())
    }
}
