//! Reconstruct attributes at the primary hit. No additional traversal or
//! implicit derivatives across different triangles, instances, or silhouettes.
use crate::scene3d::{
    passes::{Result, dispatch, invalid},
    sampling::{SamplingDevice, program, resident, scene::Layout},
};
use crate::{NativeShaderBatch, NativeShaderResource as Res, NativeTexture, ShaderPipeline};

pub(in crate::native::scene3d) struct Surfaces {
    pub image: NativeTexture,
    kernels: [Option<(u32, ShaderPipeline)>; 2],
}
impl Surfaces {
    pub fn new(d: &SamplingDevice, size: [u32; 2], packed: bool) -> Result<Self> {
        let tiles = if packed { 2 } else { 3 };
        if size
            .iter()
            .any(|v| *v > d.context.capabilities().max_texture_dimension / tiles)
        {
            return Err(invalid("surface atlas too large"));
        }
        Ok(Self {
            image: resident::texture(d, size.map(|x| x * tiles))?,
            kernels: [None, None],
        })
    }
    pub fn record(
        &mut self,
        b: &mut NativeShaderBatch,
        size: [u32; 2],
        layout: Layout,
        extended: bool,
        inputs: &[Res],
    ) -> Result<()> {
        let cached = &mut self.kernels[usize::from(extended)];
        if cached.as_ref().is_none_or(|(m, _)| *m < layout.meshes) {
            let mut code = resident::prelude(concat!(
                "\n// TI_SCENE_FUNCTIONS\n",
                include_str!("../../../../shaders/sampling/scene/packing.hlsli"),
                include_str!("../../../../shaders/sampling/scene/weights.hlsli"),
                include_str!("../../../../shaders/sampling/scene/attributes.hlsli"),
                include_str!("../../../../shaders/sampling/scene/surface.hlsli")
            ));
            if self.image.size().0 == size[0] * 2 {
                code.insert_str(0, "#define PACKED 1\n");
            }
            // Eliminate tangent, color and auxiliary UV loads only if every
            // mesh has the basic layout. Mixed scenes still branch per hit.
            if !extended {
                code.insert_str(0, "#define TI_BASIC_VERTEX 1\n");
            }
            let kernel = program::indexed_kernel(
                size,
                &["raw_data", "visibility", "mesh_buffers", "objects"],
                &code,
                "",
                "if(all(p<settings.region.xy))surface(p);}",
                layout,
            )?;
            *cached = Some((layout.meshes, kernel));
        }
        let mut args = inputs.to_vec();
        args.push(b.overwrite_texture(&self.image)?);
        dispatch(
            b,
            &cached
                .as_ref()
                .ok_or_else(|| invalid("missing surface pipeline"))?
                .1,
            &args,
        )
    }
}
