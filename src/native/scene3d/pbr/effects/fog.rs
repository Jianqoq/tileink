//! Per-view volumetric lighting. Only the accepted, unintegrated lighting
//! field is eligible for reprojection. Never reproject an entire line integral.
use super::{
    Effects, F, FogQuality, Frame, NativeContext, NativeError, NativeShaderBatch, NativeTexture,
    Params, Rc, ShaderPipeline, invalid, pipeline,
};
use crate::{
    NativeShaderResource, ShaderBinding, ShaderBindingKind as B, ShaderDispatch, ShaderKernel,
    ShaderPass, ShaderResource, ShaderResourceKind as R,
};
use std::cell::{Cell, RefCell};

#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
struct Extra {
    previous: [[f32; 4]; 4],
    eye: [f32; 4],
    spheres: [[f32; 4]; 4],
    densities: [f32; 4],
    local: [[f32; 4]; 48],
    info: [f32; 4],
}
struct History {
    camera: [[f32; 4]; 4],
    eye: [f32; 4],
    index: usize,
    accepted: Rc<Cell<bool>>,
}
pub(super) struct Grid {
    size: [u32; 3],
    history: [NativeTexture; 2],
    integrated: NativeTexture,
    last: RefCell<Option<History>>,
    kernel: ShaderPipeline,
}
pub(super) fn dimensions([w, h]: [u32; 2], q: FogQuality) -> [u32; 3] {
    let (tile, layers) = match q {
        FogQuality::Low => (24, 16),
        FogQuality::Medium => (16, 24),
        FogQuality::High => (12, 40),
        FogQuality::Ultra => (8, 64),
    };
    [
        w.div_ceil(tile),
        h.div_ceil(tile).min(16384 / layers),
        layers,
    ]
}
impl Grid {
    pub(super) fn new(
        ctx: &NativeContext,
        size: [u32; 2],
        q: FogQuality,
        sky: bool,
    ) -> Result<Self, NativeError> {
        let [w, h, n] = dimensions(size, q);
        let make = || ctx.create_texture_format([w, h * n], 1, false, F::Rgba16Float);
        let hdr = R::Texture(F::Rgba16Float);
        let color = R::Texture(F::Rgba8Unorm);
        let env = if sky {
            R::Texture(F::Rgba32Float)
        } else {
            color
        };
        let args = [
            (
                0,
                "params",
                B::Uniform(size_of::<Params>() as u32),
                R::Buffer,
            ),
            (
                7,
                "medium",
                B::Uniform(size_of::<Extra>() as u32),
                R::Buffer,
            ),
            (10, "sky_map", B::Texture, env),
            (11, "shadow_map", B::Texture, hdr),
            (5, "glow_map", B::Texture, hdr),
            (4, "hdr_out", B::WriteTexture(F::Rgba16Float), hdr),
            (8, "column_out", B::WriteTexture(F::Rgba16Float), hdr),
        ];
        let kernel = ShaderKernel::new(
            pipeline::sources(),
            "integrate_fog",
            [8, 8, 1],
            args.iter()
                .map(|&(slot, name, kind, _)| ShaderBinding {
                    slot,
                    name: name.into(),
                    kind,
                })
                .collect(),
        )
        .map_err(|e| invalid(&e.to_string()))?;
        let pass = ShaderPass {
            kernel,
            bindings: args.iter().enumerate().map(|(i, a)| (a.0, i)).collect(),
            dispatch: ShaderDispatch::Groups([w.div_ceil(8), h.div_ceil(8), 1]),
        };
        let pipeline = ShaderPipeline::new(
            args.iter()
                .enumerate()
                .map(|(index, a)| ShaderResource::External { index, kind: a.3 })
                .collect(),
            vec![pass],
        )
        .map_err(|e| invalid(&e.to_string()))?;
        Ok(Self {
            size: [w, h, n],
            history: [make()?, make()?],
            integrated: make()?,
            last: RefCell::default(),
            kernel: pipeline,
        })
    }
    pub(super) fn shape(&self, range: f32) -> [f32; 4] {
        let [w, h, n] = self.size;
        [w as f32, h as f32, n as f32, (range + 1.).log2()]
    }
    pub(super) fn bytes(&self) -> u64 {
        self.size.iter().map(|&n| u64::from(n)).product::<u64>() * 24
    }
    pub(super) fn reset(&mut self) {
        self.last.get_mut().take();
    }
    pub(super) fn record(
        &self,
        b: &mut NativeShaderBatch,
        cfg: &Params,
        frame: &Frame<'_>,
        e: Effects,
        placeholder: &NativeTexture,
        [params, sky, shadow]: [NativeShaderResource; 3],
    ) -> Result<NativeShaderResource, NativeError> {
        let mut history = self.last.borrow_mut();
        let previous = history.as_ref().filter(|p| p.accepted.get());
        let index = previous.map_or(0, |p| 1 - p.index);
        let header = &frame.table[0];
        let extra = Extra {
            previous: previous.map_or(cfg.camera, |p| p.camera),
            eye: previous.map_or(cfg.eye, |p| p.eye),
            spheres: e.fog_spheres,
            densities: e.fog_density,
            local: std::array::from_fn(|j| header[35 + j]),
            info: [header[16][2], f32::from(previous.is_some()), 0., 0.],
        };
        let info = b.buffer(bytemuck::bytes_of(&extra).to_vec())?;
        let old = b.import_texture(previous.map_or(placeholder, |p| &self.history[p.index]))?;
        let next = b.overwrite_texture(&self.history[index])?;
        let integrated = b.overwrite_texture(&self.integrated)?;
        b.record(
            &self.kernel,
            &[params, info, sky, shadow, old, next, integrated],
        )?;
        *history = Some(History {
            camera: cfg.camera,
            eye: cfg.eye,
            index,
            accepted: b.batch.acceptance(),
        });
        Ok(integrated)
    }
}
#[test]
fn volume_budget_caps_height_and_validates_local_media() {
    for quality in FogQuality::ALL {
        let [x, y, z] = dimensions([16383, 16384], quality);
        assert!(x > 0 && y * z <= 16384);
    }
    let mut effect = Effects {
        volume_range: 64.,
        ..Default::default()
    };
    assert!(effect.valid() && effect.enabled());
    effect.fog_density[0] = 0.1;
    assert!(!effect.valid());
    effect.fog_spheres[0] = [0., 0., 0., 2.];
    assert!(effect.valid());
    effect.volume_range = f32::NAN;
    assert!(!effect.valid());
}
