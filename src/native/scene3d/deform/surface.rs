//! A raster read may follow an arbitrary sequence of direct writes. Fill
//! the texture on demand, without publishing a second pose revision.
use super::{NativeContext, NativeError, NativeTexture};
use crate::native::runtime::pose::Storage;

impl Storage {
    pub(in crate::native::scene3d) fn texture(
        &self,
        ctx: &NativeContext,
    ) -> Result<NativeTexture, NativeError> {
        let image = self.target(ctx)?;
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        {
            if !image.state.initialized.get()
                && let Some(vertices) = self.current(ctx)
            {
                use super::{
                    B, F, NativeShaderBatch, NativeShaderResource, R, ShaderSources, invalid,
                };
                let mut batch = NativeShaderBatch::new(ctx);
                let src = NativeShaderResource(
                    batch
                        .batch
                        .read_buffer(&vertices)
                        .map_err(NativeError::Recording)?,
                );
                let dst = batch.overwrite_texture(&image)?;
                let kernel = super::super::sampling::compute_program(
                    ShaderSources {
                        hlsl: Some(
                            include_str!("../../../shaders/sampling/scene/pose_atlas.hlsl").into(),
                        ),
                        metal: None,
                    },
                    "pose_atlas",
                    [self.size[0] / 8, self.size[1] * 8],
                    &[R::Buffer, R::Texture(F::Rgba32Float)],
                    vec![
                        (0, "vertices", B::ReadBuffer),
                        (1, "atlas", B::WriteTexture(F::Rgba32Float)),
                    ],
                )
                .map_err(|e| invalid(&e.to_string()))?;
                batch.record(&kernel, &[src, dst])?;
                drop(batch.submit()?);
            }
            // Sustained raster use goes straight to the atlas next time.
            self.mark_raster_read();
        }
        Ok(image)
    }
}

impl super::Stream {
    pub(in crate::native::scene3d) fn raster(
        &self,
        batch: &mut super::ComputeBatch,
    ) -> Result<crate::native::runtime::compute::ResourceId, NativeError> {
        batch
            .import_texture(&self.storage.texture(&self.context)?)
            .map_err(NativeError::Recording)
    }
}
