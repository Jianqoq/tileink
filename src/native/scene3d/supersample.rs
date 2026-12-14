//! Spatial reference sampling for a PBR view. Rasterize the real scene at
//! the requested density and average in linear light, preserving alpha. UI
//! and text are composed later at the native display size.
use super::{
    NativeError, NativeTexture, Renderer3D, SceneFrame, View, invalid, pbr, record_passes,
};
use crate::{
    NativeShaderBatch, ShaderBinding, ShaderBindingKind as B, ShaderDispatch, ShaderKernel,
    ShaderPass, ShaderPipeline, ShaderResource, ShaderResourceKind as R, ShaderSources,
    ShaderTextureFormat as F,
};

/// Number of samples on each image axis. Two and Four shade 4 and 16
/// positions respectively, including the material and lighting at each.
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum Supersampling {
    #[default]
    Off = 1,
    Two = 2,
    Four = 4,
}
impl Supersampling {
    #[must_use]
    pub fn extent(self, [w, h]: [u32; 2], limit: u32) -> Option<[u32; 2]> {
        let size = [w.checked_mul(self as u32)?, h.checked_mul(self as u32)?];
        size.iter().all(|&x| x <= limit).then_some(size)
    }
}
#[derive(Default)]
pub(super) struct Spatial {
    mode: Supersampling,
    cached: Option<(NativeTexture, ShaderPipeline)>,
}
impl Spatial {
    pub(super) const fn scale(&self) -> u32 {
        self.mode as u32
    }
    pub(super) fn active(&self) -> bool {
        self.mode != Supersampling::Off
    }
}
impl Renderer3D {
    /// Select spatial supersampling for subsequent PBR scenes. Independent
    /// of attachment coverage, post processing and the final output size.
    pub fn set_supersampling(&mut self, mode: Supersampling) {
        if self.spatial.mode != mode {
            self.spatial = Spatial { mode, cached: None };
            self.reset_history();
        }
    }
}
impl pbr::Scene<'_> {
    pub(super) fn supersample(
        &self,
        r: &mut Renderer3D,
        target: &NativeTexture,
        size: [u32; 2],
        view: View,
        light: pbr::Illumination<'_>,
    ) -> Result<SceneFrame, NativeError> {
        let ctx = r.context.clone();
        let mode = r.spatial.mode;
        let internal = mode
            .extent(size, ctx.capabilities().max_texture_dimension)
            .ok_or_else(|| invalid("supersampling exceeds device limits"))?;
        if target.size != size
            || target.format != F::Rgba8Unorm
            || target.array
            || !ctx.shares_device(&target.context)
            || target.aliases(light.primary.environment)
        {
            return Err(invalid("invalid supersampling output"));
        }
        if r.spatial
            .cached
            .as_ref()
            .is_none_or(|(tex, _)| tex.size != internal)
        {
            r.spatial.cached = Some((
                ctx.create_texture(internal[0], internal[1])?,
                resolve(size).map_err(|e| invalid(&e.to_string()))?,
            ));
        }
        let source = r
            .spatial
            .cached
            .as_ref()
            .ok_or_else(|| invalid("missing supersampling source"))?
            .0
            .clone();
        let mut frame = self.render_at(
            r,
            &source,
            super::resolution::Plan::native(internal),
            view,
            light,
        )?;
        frame.stats.surface_bytes += u64::from(internal[0]) * u64::from(internal[1]) * 4;
        let submissions = record_passes(|work| {
            work.append(&mut frame.submissions);
            let start = std::time::Instant::now();
            let mut batch = NativeShaderBatch::new(&ctx);
            let args = [
                batch.buffer(bytemuck::bytes_of(&[size[0], size[1], mode as u32, 0]).to_vec())?,
                batch.import_texture(&source)?,
                batch.overwrite_texture(target)?,
            ];
            let (_, program) = r
                .spatial
                .cached
                .as_ref()
                .ok_or_else(|| invalid("missing supersampling kernel"))?;
            batch.record(program, &args)?;
            work.push(batch.submit()?.measured("Spatial resolve", start, 0));
            Ok(())
        })?;
        Ok(SceneFrame {
            submissions,
            stats: frame.stats,
        })
    }
}
fn resolve([w, h]: [u32; 2]) -> Result<ShaderPipeline, crate::ShaderError> {
    let source = |text: &str| {
        text.replace(
            "/* RESOLVE */",
            include_str!("../../shaders/supersample.hlsli"),
        )
    };
    let kernel = ShaderKernel::new(
        ShaderSources {
            hlsl: Some(source(include_str!("../../shaders/supersample.hlsl"))),
            metal: Some(source(include_str!("../../shaders/supersample.metal"))),
        },
        "downsample",
        [8, 8, 1],
        [
            (0, "params", B::Uniform(16)),
            (1, "source_map", B::Texture),
            (2, "resolved", B::WriteTexture(F::Rgba8Unorm)),
        ]
        .into_iter()
        .map(|(slot, name, kind)| ShaderBinding {
            slot,
            name: name.into(),
            kind,
        })
        .collect(),
    )?;
    let image = R::Texture(F::Rgba8Unorm);
    ShaderPipeline::new(
        [R::Buffer, image, image]
            .into_iter()
            .enumerate()
            .map(|(index, kind)| ShaderResource::External { index, kind })
            .collect(),
        vec![ShaderPass {
            kernel,
            bindings: vec![(0, 0), (1, 1), (2, 2)],
            dispatch: ShaderDispatch::Groups([w.div_ceil(8), h.div_ceil(8), 1]),
        }],
    )
}
