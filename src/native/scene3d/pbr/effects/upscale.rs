//! HDR reconstruction precedes lens effects and UI. RR can upscale in its
//! own evaluation, so only ordinary raster and NRD views need a second feature.
use super::{
    F, Filters, Frame, Key, NativeContext, NativeError, NativeShaderBatch, NativeTexture, Params,
    Rc, ShaderPipeline, invalid,
};
use crate::native::runtime::reconstruction::{Camera, Frame as Sample, Pass, Session};
use crate::{
    NativeSubmission, ShaderBinding, ShaderBindingKind as B, ShaderDispatch, ShaderKernel,
    ShaderPass, ShaderResource, ShaderResourceKind as R, ShaderSources,
};
use glam::{Mat4, Vec3};
use std::cell::Cell;

pub(super) struct Scale {
    pub depth: NativeTexture,
    pub motion: NativeTexture,
    inverted: NativeTexture,
    feature: Option<(Rc<Session>, NativeTexture)>,
    kernel: ShaderPipeline,
    previous: Cell<Option<Mat4>>,
}

impl Scale {
    pub fn new(ctx: &NativeContext, key: Key) -> Result<Self, NativeError> {
        let plan = key.plan;
        let image = |size| ctx.create_texture_format(size, 1, false, F::Rgba16Float);
        let feature = if key.rr {
            None
        } else {
            let session = Session::dlss(ctx, plan.input, plan.output, plan.mode as u32, 0, 0)
                .ok_or_else(|| invalid("DLSS feature creation failed"))?;
            Some((session, image(plan.output)?))
        };
        Ok(Self {
            depth: ctx.create_texture(plan.output[0], plan.output[1])?,
            motion: image(plan.input)?,
            inverted: image(plan.input)?,
            feature,
            kernel: pipeline(plan.input, key.warp).map_err(|e| invalid(&e.to_string()))?,
            previous: Cell::new(None),
        })
    }
    pub fn reset(&self) {
        self.previous.set(None);
    }
    pub fn bytes_per_output(&self) -> u64 {
        4 + 8 * u64::from(self.feature.is_some())
    }
    pub fn prepare(
        &self,
        f: &Frame<'_>,
        filters: &Filters,
        lit: &NativeTexture,
        params: &Params,
        index: u32,
        submissions: &mut Vec<NativeSubmission>,
    ) -> Result<Option<NativeTexture>, NativeError> {
        let start = std::time::Instant::now();
        let mut b = NativeShaderBatch::new(f.ctx);
        let depth = f
            .targets
            .depth
            .as_ref()
            .ok_or_else(|| invalid("missing DLSS depth"))?;
        let objects = filters
            .objects
            .as_ref()
            .ok_or_else(|| invalid("missing DLSS object ids"))?;
        let [w, h, x, y] = params.extent;
        let camera = Mat4::from_translation(Vec3::new(-2. * x / w, 2. * y / h, 0.)) * f.camera;
        let previous = self.previous.get().unwrap_or(camera);
        let mut setup = [[0.; 4]; 6];
        setup[0] = params.extent;
        setup[1..5].copy_from_slice(
            &(previous.as_dmat4() * camera.as_dmat4().inverse())
                .as_mat4()
                .to_cols_array_2d(),
        );
        setup[5][0] = params.energy[3];
        let delta = f.targets.warp.as_ref().map_or(depth, |(_, t)| t);
        let args = [
            b.buffer(bytemuck::cast_slice(&setup).to_vec())?,
            b.import_texture(depth)?,
            b.import_texture(objects)?,
            b.buffer(bytemuck::cast_slice(&filters.motion.table).to_vec())?,
            b.import_texture(delta)?,
            b.overwrite_texture(&self.motion)?,
            b.overwrite_texture(&self.inverted)?,
        ];
        b.record(&self.kernel, &args)?;
        let result = if let Some((session, output)) = &self.feature {
            // Slots shared with RR are unused here. Alias a read-only guide so
            // the bridge needs no dummy allocation for unused ray signals.
            let mut images = [args[5].0; 9];
            images[2] = args[6].0;
            images[6] = b.import_texture(lit)?.0;
            images[8] = b.overwrite_texture(output)?.0;
            let current = Camera {
                jitter: [-x, -y],
                ..Camera::default()
            };
            let frame = Sample {
                current,
                previous: current,
                sun: [0.; 3],
                index: if self.previous.get().is_some() {
                    index
                } else {
                    0
                },
            };
            b.batch
                .reconstruct(Pass {
                    session: Rc::clone(session),
                    frame,
                    images,
                })
                .map_err(NativeError::Recording)?;
            Some(output.clone())
        } else {
            None
        };
        let label = if result.is_some() {
            "DLSS Super Resolution"
        } else {
            "Upscale motion"
        };
        submissions.push(b.submit()?.measured(label, start, 0));
        self.previous.set(Some(camera));
        Ok(result)
    }
}

fn pipeline([w, h]: [u32; 2], warp: bool) -> Result<ShaderPipeline, crate::ShaderError> {
    let sources = ShaderSources {
        hlsl: Some(include_str!("../../../../shaders/upscale.hlsl").replace(
            "/* MOTION */",
            include_str!("../../../../shaders/motion.hlsli"),
        )),
        metal: None,
    };
    let output = B::WriteTexture(F::Rgba16Float);
    let kernel = ShaderKernel::new(
        sources,
        "prepare_dlss",
        [8, 8, 1],
        [
            ("params", B::Uniform(96)),
            ("depth_map", B::Texture),
            ("ids", B::Texture),
            ("transforms", B::ReadBuffer),
            ("pose", B::Texture),
            ("motion_out", output),
            ("depth_out", output),
        ]
        .into_iter()
        .enumerate()
        .map(|(i, (name, kind))| ShaderBinding {
            slot: i as u32,
            name: name.into(),
            kind,
        })
        .collect(),
    )?;
    let hdr = R::Texture(F::Rgba16Float);
    let color = R::Texture(F::Rgba8Unorm);
    ShaderPipeline::new(
        [
            R::Buffer,
            color,
            color,
            R::Buffer,
            if warp { hdr } else { color },
            hdr,
            hdr,
        ]
        .into_iter()
        .enumerate()
        .map(|(index, kind)| ShaderResource::External { index, kind })
        .collect(),
        vec![ShaderPass {
            kernel,
            bindings: (0..7).map(|i| (i as u32, i)).collect(),
            dispatch: ShaderDispatch::Groups([w.div_ceil(8), h.div_ceil(8), 1]),
        }],
    )
}
