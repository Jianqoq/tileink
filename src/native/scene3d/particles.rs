//! Deterministic ballistic GPU particles. Simulation is evaluated at an
//! explicit clock, so a second camera, a paused game or a seek never adds dt.
//!
//! One invocation per slot, then conservative 16 px tile masks and a single
//! depth-tested, additive resolve before screen AA. No host particle arrays.
use super::{
    Mat4, NativeContext, NativeError, NativeSubmission, NativeTexture, Renderer3D, Vec3, invalid,
};
use crate::{
    NativeShaderBatch, NativeShaderResource, ShaderBinding, ShaderBindingKind as B, ShaderDispatch,
    ShaderKernel, ShaderPass, ShaderPipeline, ShaderResource, ShaderResourceKind as R,
    ShaderSources, ShaderTextureFormat as F,
};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Emitter {
    pub position: Vec3,
    pub velocity: Vec3,
    /// Per-axis uniform launch noise, in world units per second.
    pub spread: f32,
    pub gravity: f32,
    pub color: [f32; 3],
    pub count: u32,
    pub lifetime: f32,
    pub seconds: f32,
    pub seed: u32,
    /// Length in seconds, clipped to the current particle lifetime.
    pub trail: f32,
    /// Four evenly spaced keys over normalized age.
    pub radius: [f32; 4],
    pub opacity: [f32; 4],
}
impl Default for Emitter {
    fn default() -> Self {
        Self {
            position: Vec3::ZERO,
            velocity: Vec3::Y * 2.,
            spread: 1.,
            gravity: 2.4,
            color: [1., 0.58, 0.12],
            count: 64,
            lifetime: 1.8,
            seconds: 1.,
            seed: 7,
            trail: 0.13,
            radius: [0.025, 0.064, 0.035, 0.],
            opacity: [0.2, 1., 0.7, 0.],
        }
    }
}
impl Emitter {
    pub const MAX_COUNT: u32 = 128;
    #[must_use]
    pub fn valid(&self) -> bool {
        self.position.is_finite()
            && self.velocity.is_finite()
            && self.velocity.abs().max_element() <= 1e5
            && (0. ..=1e5).contains(&self.spread)
            && (-1e5..=1e5).contains(&self.gravity)
            && self.color.iter().all(|v| (0. ..=16.).contains(v))
            && (1..=Self::MAX_COUNT).contains(&self.count)
            && (0.001..=3600.).contains(&self.lifetime)
            && (0. ..=1e8).contains(&self.seconds)
            && (0. ..=self.lifetime).contains(&self.trail)
            && self.radius.iter().all(|v| (0. ..=1e4).contains(v))
            && self.opacity.iter().all(|v| (0. ..=1.).contains(v))
    }
}
impl Renderer3D {
    /// Replace the emitters in this independent view. An empty slice releases
    /// the optional surface. Only the physically based scene path uses them.
    /// # Errors
    /// Rejects invalid curves, non-finite input or more than 32 emitters.
    pub fn set_emitters(&mut self, sources: &[Emitter]) -> Result<(), NativeError> {
        if sources.len() > 32 || sources.iter().any(|s| !s.valid()) {
            return Err(invalid("invalid particle emitter or count"));
        }
        self.particles.sources.clear();
        self.particles.sources.extend_from_slice(sources);
        if sources.is_empty() && !self.particles.spray.reserved() {
            self.particles.pass = None;
        }
        Ok(())
    }
}
#[derive(Default)]
pub(super) struct System {
    sources: Vec<Emitter>,
    pub(super) spray: super::spray::Spray,
    pass: Option<Pass>,
    draw_pass: bool,
}
struct Pass {
    size: [u32; 2],
    count: usize,
    scene: NativeTexture,
    pipeline: ShaderPipeline,
}
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
struct Params {
    camera: [[f32; 4]; 4],
    grid: [u32; 4],
}
impl System {
    pub(super) fn prepare(
        &mut self,
        ctx: &NativeContext,
        size: [u32; 2],
        lit: bool,
    ) -> Result<u64, NativeError> {
        // Prime the shaders and reserve the batch on first water contact.
        // An idle vessel otherwise stalls on the first throttle input.
        self.draw_pass = false;
        let count = self.sources.len() + usize::from(self.spray.reserved());
        if count == 0 || !lit {
            self.pass = None;
            return Ok(0);
        }
        if self
            .pass
            .as_ref()
            .is_none_or(|p| p.size != size || p.count != count)
        {
            self.draw_pass = true;
            let pipeline = build(size, count as u32).map_err(|e| invalid(&e.to_string()))?;
            let scene = ctx.create_texture(size[0], size[1])?;
            self.pass = Some(Pass {
                size,
                count,
                scene,
                pipeline,
            });
        }
        self.draw_pass |= !self.sources.is_empty() || self.spray.active();
        Ok(4 * u64::from(size[0]) * u64::from(size[1])
            + count as u64
                * (128 * 48
                    + 16 * u64::from(size[0].div_ceil(16)) * u64::from(size[1].div_ceil(16))))
    }
    pub(super) fn input(&self) -> Option<&NativeTexture> {
        self.pass
            .as_ref()
            .filter(|_| self.draw_pass)
            .map(|p| &p.scene)
    }
    pub(super) fn draw(
        &self,
        ctx: &NativeContext,
        camera: Mat4,
        depth: &NativeTexture,
        out: &NativeTexture,
    ) -> Result<NativeSubmission, NativeError> {
        let start = std::time::Instant::now();
        let p = self
            .pass
            .as_ref()
            .ok_or_else(|| invalid("missing particle resources"))?;
        let [w, h] = p.size;
        let words = p.count as u32 * 4;
        let cols = w.div_ceil(16);
        let params = Params {
            camera: camera.to_cols_array_2d(),
            grid: [w, h, words, cols],
        };
        let mut data = Vec::with_capacity(p.count * 6);
        let focal = camera.row(1).truncate().length();
        for s in &self.sources {
            data.extend([
                s.position.extend(s.seconds).to_array(),
                s.velocity.extend(s.spread).to_array(),
                [
                    s.lifetime,
                    s.count as f32,
                    s.trail,
                    (s.seed & 0x00ff_ffff) as f32,
                ],
                [s.color[0], s.color[1], s.color[2], s.gravity],
                s.radius.map(|v| v * focal),
                s.opacity,
            ]);
        }
        self.spray.encode(&mut data, focal);
        let mut batch = NativeShaderBatch::new(ctx);
        let mut scratch = |n| {
            batch
                .batch
                .scratch(n)
                .map(NativeShaderResource)
                .map_err(NativeError::Recording)
        };
        let particles = scratch(p.count * 128 * 48)?;
        let masks = scratch(words as usize * cols as usize * h.div_ceil(16) as usize * 4)?;
        let args = [
            batch.buffer(bytemuck::bytes_of(&params).to_vec())?,
            batch.buffer(bytemuck::cast_slice(&data).to_vec())?,
            particles,
            masks,
            batch.import_texture(&p.scene)?,
            batch.import_texture(depth)?,
            batch.overwrite_texture(out)?,
        ];
        batch.record(&p.pipeline, &args)?;
        Ok(batch.submit()?.measured("Particles", start, 0))
    }
}
fn build([w, h]: [u32; 2], n: u32) -> Result<ShaderPipeline, crate::ShaderError> {
    let source = |template: &str| {
        template
            .replace(
                "/* SHARED */",
                include_str!("../../shaders/particles.hlsli"),
            )
            .replace(
                "/* SIM */",
                include_str!("../../shaders/particles_sim.hlsli"),
            )
            .replace(
                "/* BIN */",
                include_str!("../../shaders/particles_bin.hlsli"),
            )
            .replace(
                "/* DRAW */",
                include_str!("../../shaders/particles_draw.hlsli"),
            )
    };
    let src = ShaderSources {
        hlsl: Some(source(include_str!("../../shaders/particles.hlsl"))),
        metal: Some(source(include_str!("../../shaders/particles.metal"))),
    };
    let tex = R::Texture(F::Rgba8Unorm);
    let resources = [R::Buffer, R::Buffer, R::Buffer, R::Buffer, tex, tex, tex]
        .into_iter()
        .enumerate()
        .map(|(index, kind)| ShaderResource::External { index, kind })
        .collect();
    let mut passes = Vec::new();
    let mut pass = |name,
                    group,
                    dispatch,
                    bindings: &[(u32, &str, B, usize)]|
     -> Result<(), crate::ShaderError> {
        let mut args = bindings.to_vec();
        args.insert(0, (0, "cfg", B::Uniform(size_of::<Params>() as u32), 0));
        let kernel = ShaderKernel::new(
            src.clone(),
            name,
            group,
            args.iter()
                .map(|&(slot, name, kind, _)| ShaderBinding {
                    slot,
                    name: name.into(),
                    kind,
                })
                .collect(),
        )?;
        passes.push(ShaderPass {
            kernel,
            bindings: args
                .iter()
                .map(|&(slot, _, _, index)| (slot, index))
                .collect(),
            dispatch: ShaderDispatch::Groups(dispatch),
        });
        Ok(())
    };
    pass(
        "simulate",
        [64, 1, 1],
        [n * 2, 1, 1],
        &[
            (1, "sources", B::ReadBuffer, 1),
            (2, "states", B::ReadWriteBuffer, 2),
        ],
    )?;
    pass(
        "bin_particles",
        [8, 8, 1],
        [w.div_ceil(128), h.div_ceil(128), 1],
        &[
            (3, "sprites", B::ReadBuffer, 2),
            (4, "masks", B::ReadWriteBuffer, 3),
        ],
    )?;
    pass(
        "draw_particles",
        [8, 8, 1],
        [w.div_ceil(8), h.div_ceil(8), 1],
        &[
            (3, "sprites", B::ReadBuffer, 2),
            (5, "bins", B::ReadBuffer, 3),
            (6, "scene_map", B::Texture, 4),
            (7, "depth_map", B::Texture, 5),
            (8, "output_map", B::WriteTexture(F::Rgba8Unorm), 6),
        ],
    )?;
    ShaderPipeline::new(resources, passes)
}
