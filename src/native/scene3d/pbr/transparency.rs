//! Depth peeling selects the nearest remaining transparent fragment at each
//! pixel. Opaque color and depth survive independently of the layer budget.
//! Ping-pong storage keeps memory independent of the number of layers.
use super::{
    Frame, NativeContext, NativeError, NativeShaderBatch, NativeSubmission, NativeTexture, Rc,
    Scene, Stage, graphics, invalid,
};
use crate::{
    ShaderBinding, ShaderBindingKind as B, ShaderDispatch, ShaderKernel, ShaderPass,
    ShaderPipeline, ShaderResource, ShaderResourceKind as R, ShaderSources,
    ShaderTextureFormat as F,
};
pub(super) struct Layers {
    pub(super) samples: u32,
    pub(super) surface: Rc<graphics::Surface>,
    pub(super) z: [NativeTexture; 2],
    opaque: NativeTexture,
    layer: NativeTexture,
    accumulated: [NativeTexture; 2],
    combine: ShaderPipeline,
    finish: ShaderPipeline,
}
#[derive(Clone, Copy)]
pub(super) struct Resolve {
    pub layers: u8,
    pub exposure: f32,
    pub all_unlit: bool,
}
impl Layers {
    pub(super) fn new(
        ctx: &NativeContext,
        size: [u32; 2],
        samples: u32,
        program: graphics::Program,
    ) -> Result<Self, NativeError> {
        let hdr = || ctx.create_texture_format(size, 1, false, F::Rgba16Float);
        let z = || ctx.create_texture(size[0], size[1]);
        let key = graphics::SurfaceKey {
            guides: false,
            size,
            samples,
            blend: false,
            program,
            hdr: true,
        };
        Ok(Self {
            samples,
            surface: Rc::new(
                ctx.adapter
                    .graphics_surface(key, &ctx.pipelines)
                    .map_err(NativeError::Recording)?,
            ),
            z: [z()?, z()?],
            opaque: hdr()?,
            layer: hdr()?,
            accumulated: [hdr()?, hdr()?],
            combine: pipeline(size, false).map_err(|e| invalid(&e.to_string()))?,
            finish: pipeline(size, true).map_err(|e| invalid(&e.to_string()))?,
        })
    }
    pub(super) const fn bytes_per_pixel(&self) -> u64 {
        4 * 8 + 2 * 4 + 12 * self.samples as u64
    }
    pub(super) fn render(
        &self,
        scene: &Scene<'_>,
        frame: &Frame<'_>,
        target: &NativeTexture,
        params: Resolve,
        work: &mut Vec<NativeSubmission>,
    ) -> Result<(), NativeError> {
        work.push(scene.pass(frame, Stage::Opaque, &self.opaque)?);
        let mut front = &self.opaque;
        let [w, h] = frame.targets.size;
        for i in 0..params.layers {
            let at = usize::from(i % 2);
            if i + 1 < params.layers {
                work.push(scene.pass(frame, Stage::LayerDepth(i), &self.z[at])?);
            }
            work.push(scene.pass(frame, Stage::Layer(i), &self.layer)?);
            let start = std::time::Instant::now();
            let mut batch = NativeShaderBatch::new(frame.ctx);
            let config = batch.buffer(bytemuck::bytes_of(&[w, h, u32::from(i), 0]).to_vec())?;
            let accumulated = batch.import_texture(front)?;
            let layer = batch.import_texture(&self.layer)?;
            front = &self.accumulated[at];
            // Each dispatch overwrites every pixel in this private HDR image.
            let next = batch.overwrite_texture(front)?;
            batch.record(&self.combine, &[config, accumulated, layer, next])?;
            work.push(batch.submit()?.measured("Accumulate layer", start, 0));
        }
        if frame.targets.effects.is_some() {
            // Combine into the effect chain without tone mapping the transparent
            // layers. Its last pass owns the only display conversion.
            let start = std::time::Instant::now();
            let mut batch = NativeShaderBatch::new(frame.ctx);
            let cfg = batch.buffer(bytemuck::bytes_of(&[w, h, 1, 0]).to_vec())?;
            let front = batch.import_texture(front)?;
            let back = batch.import_texture(&self.opaque)?;
            let dst = batch.overwrite_texture(target)?;
            batch.record(&self.combine, &[cfg, front, back, dst])?;
            work.push(batch.submit()?.measured("Resolve layers", start, 0));
            return Ok(());
        }
        let start = std::time::Instant::now();
        let mut batch = NativeShaderBatch::new(frame.ctx);
        let config = batch.buffer(
            bytemuck::bytes_of(&[w, h, u32::from(params.all_unlit), params.exposure.to_bits()])
                .to_vec(),
        )?;
        let transparent = batch.import_texture(front)?;
        let opaque = batch.import_texture(&self.opaque)?;
        let out = batch.import_texture(target)?;
        batch.record(&self.finish, &[config, transparent, opaque, out])?;
        work.push(batch.submit()?.measured("Resolve layers", start, 0));
        Ok(())
    }
}
fn pipeline([w, h]: [u32; 2], finish: bool) -> Result<ShaderPipeline, Box<dyn std::error::Error>> {
    let common = include_str!("../../../shaders/layers.hlsli");
    let sources = ShaderSources {
        hlsl: Some(include_str!("../../../shaders/layers.hlsl").replace("/* COMMON */", common)),
        metal: Some(include_str!("../../../shaders/layers.metal").replace("/* COMMON */", common)),
    };
    let (name, slot, output, format) = if finish {
        ("finish_layers", 4, "result_map", F::Rgba8Unorm)
    } else {
        ("accumulate_layer", 3, "accum_map", F::Rgba16Float)
    };
    let layout = [
        (0, "config", B::Uniform(16)),
        (1, "front_map", B::Texture),
        (2, "back_map", B::Texture),
        (slot, output, B::WriteTexture(format)),
    ];
    let kernel = ShaderKernel::new(
        sources,
        name,
        [8, 8, 1],
        layout
            .iter()
            .map(|&(slot, name, kind)| ShaderBinding {
                slot,
                name: name.into(),
                kind,
            })
            .collect(),
    )?;
    let pass = ShaderPass {
        kernel,
        bindings: layout
            .iter()
            .enumerate()
            .map(|(index, b)| (b.0, index))
            .collect(),
        dispatch: ShaderDispatch::Groups([w.div_ceil(8), h.div_ceil(8), 1]),
    };
    let hdr = R::Texture(F::Rgba16Float);
    let resources = [R::Buffer, hdr, hdr, R::Texture(format)]
        .into_iter()
        .enumerate()
        .map(|(index, kind)| ShaderResource::External { index, kind })
        .collect();
    Ok(ShaderPipeline::new(resources, vec![pass])?)
}
