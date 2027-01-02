//! Atomic RTXPT guide packing, Ray Reconstruction and output composition.
use crate::native::runtime::reconstruction::{
    self as sdk,
    ray_sdk::{Camera, Frame},
};
use crate::scene3d::passes::{Result, dispatch, invalid};
use crate::{
    NativeError, NativeShaderBatch, NativeShaderResource as Res, NativeTexture, ShaderBinding,
    ShaderBindingKind as B, ShaderDispatch, ShaderKernel, ShaderPass, ShaderPipeline,
    ShaderResource, ShaderResourceKind as R, ShaderSources, ShaderTextureFormat as F,
};
use std::rc::Rc;

#[derive(Clone, Copy)]
pub(in crate::native::scene3d) enum FilterStage {
    Prepare,
    Compose,
    Upscale,
}

pub(in crate::native::scene3d) struct Prepared {
    bindings: Vec<Res>,
}

pub(in crate::native::scene3d) fn pack(
    shader: &ShaderPipeline,
    batch: &mut NativeShaderBatch,
    [color, layers]: [&NativeTexture; 2],
    frame: &Frame,
    targets: &[NativeTexture],
) -> Result<Prepared> {
    let [x, y] = jitter_correction(frame.current.jitter, frame.previous.jitter);
    // Project the virtual hit once in the guide pass, never inside the
    // per-bounce transport loop. Both transforms are unjittered, reverse Z.
    let vp = |c: &Camera| {
        glam::Mat4::from_cols_array(&c.projection) * glam::Mat4::from_cols_array(&c.view)
    };
    let [jx, jy] = frame.current.jitter;
    let mut constants = vec![[x, y, jx, jy]];
    constants.extend(vp(&frame.current).inverse().transpose().to_cols_array_2d());
    constants.extend(vp(&frame.previous).transpose().to_cols_array_2d());
    let params = batch.buffer(bytemuck::cast_slice(&constants).to_vec())?;
    let combined = batch.import_texture(color)?;
    let atlas = batch.import_texture(layers)?;
    let mut args = Vec::with_capacity(3 + targets.len());
    args.extend([params, atlas, combined]);
    for target in targets {
        args.push(batch.overwrite_texture(target)?);
    }
    dispatch(batch, shader, &args)?;
    Ok(Prepared { bindings: args })
}

pub(in crate::native::scene3d) fn reconstruct(
    session: &Rc<sdk::Session>,
    batch: &mut NativeShaderBatch,
    frame: Frame,
    prepared: &Prepared,
    result: &NativeTexture,
) -> Result<Res> {
    let filtered = batch.overwrite_texture(result)?;
    let images = prepared.bindings[3..]
        .iter()
        .chain([&filtered])
        .map(|v| v.0)
        .collect();
    batch
        .batch
        .reconstruct(sdk::Pass {
            session: Rc::clone(session),
            params: sdk::Parameters::Filter(Box::new(frame)),
            images,
        })
        .map_err(NativeError::Recording)?;
    Ok(filtered)
}

pub(in crate::native::scene3d) fn compose(
    shader: &ShaderPipeline,
    batch: &mut NativeShaderBatch,
    prepared: &Prepared,
    filtered: Res,
    output: Res,
) -> Result<()> {
    let [params, atlas, combined] = prepared.bindings[..3] else {
        return Err(invalid("missing packed RR bindings"));
    };
    dispatch(batch, shader, &[params, filtered, combined, atlas, output])
}

pub(in crate::native::scene3d) fn pipeline(
    [w, h]: [u32; 2],
    stage: FilterStage,
) -> Result<ShaderPipeline> {
    let mut bindings = Vec::new();
    let mut resources = Vec::new();
    let mut bind = |name: &str, kind, usage| {
        let index = bindings.len();
        bindings.push(ShaderBinding {
            name: name.into(),
            slot: index as u32,
            kind,
        });
        resources.push(ShaderResource::External { index, kind: usage });
    };
    let (entry, source) = match stage {
        FilterStage::Prepare => {
            bind("Params", B::Uniform(9 * 16), R::Buffer);
            bind("layers", B::Texture, R::Texture(F::Rgba32Float));
            bind("combined", B::Texture, R::Texture(F::Rgba32Float));
            let outputs: [&str; sdk::RTXPT_FORMATS.len() - 1] = [
                "motion_out",
                "normal_out",
                "depth_out",
                "diffuse_out",
                "specular_out",
                "hdr_out",
                "reflection_out",
            ];
            for (name, format) in outputs.into_iter().zip(sdk::RTXPT_FORMATS) {
                bind(name, B::WriteTexture(format), R::Texture(format));
            }
            (
                "prepare",
                include_str!("../../../../shaders/sampling/scene/rtxpt_prepare.hlsl"),
            )
        }
        FilterStage::Compose | FilterStage::Upscale => {
            bind("Params", B::Uniform(9 * 16), R::Buffer);
            bind("filtered", B::Texture, R::Texture(F::Rgba16Float));
            bind("combined", B::Texture, R::Texture(F::Rgba32Float));
            bind("layers", B::Texture, R::Texture(F::Rgba32Float));
            bind(
                "result",
                B::WriteTexture(F::Rgba32Float),
                R::Texture(F::Rgba32Float),
            );
            (
                "copy_result",
                if matches!(stage, FilterStage::Upscale) {
                    concat!(
                        "#define SCALED_RR_OUTPUT 1\n",
                        include_str!("../../../../shaders/sampling/scene/rtxpt_copy.hlsl")
                    )
                } else {
                    include_str!("../../../../shaders/sampling/scene/rtxpt_copy.hlsl")
                },
            )
        }
    };
    let slots = (0..bindings.len()).map(|i| (i as u32, i)).collect();
    let kernel = ShaderKernel::new(
        ShaderSources {
            hlsl: Some(source.into()),
            metal: None,
        },
        entry,
        [8, 8, 1],
        bindings,
    )
    .map_err(|e| invalid(&e.to_string()))?;
    ShaderPipeline::new(
        resources,
        vec![ShaderPass {
            kernel,
            bindings: slots,
            dispatch: ShaderDispatch::Groups([w.div_ceil(8), h.div_ceil(8), 1]),
        }],
    )
    .map_err(|e| invalid(&e.to_string()))
}

#[test]
fn rtxpt_uses_only_seven_guides_and_one_copy() {
    let pack = pipeline([31, 17], FilterStage::Prepare).unwrap();
    let copy = pipeline([31, 17], FilterStage::Compose).unwrap();
    assert_eq!(pack.passes().len(), 1);
    assert_eq!(copy.passes().len(), 1);
    let bindings = pack.passes()[0].kernel.bindings();
    assert_eq!(bindings.len(), 3 + 7);
    for (slot, (name, format)) in [
        ("motion_out", F::Rg16Float),
        ("normal_out", F::Rgba16Float),
        ("depth_out", F::R32Float),
        ("diffuse_out", F::Rgba16Float),
        ("specular_out", F::Rgba16Float),
        ("hdr_out", F::Rgba16Float),
        ("reflection_out", F::Rg16Float),
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(bindings[slot + 3].name, name);
        assert_eq!(bindings[slot + 3].kind, B::WriteTexture(format));
    }
    let compose = copy.passes()[0].kernel.bindings();
    assert_eq!(compose.len(), 5);
    for (slot, input) in [(0, 0), (2, 2), (3, 1)] {
        assert_eq!(compose[slot].name, bindings[input].name);
        assert_eq!(compose[slot].kind, bindings[input].kind);
    }
    assert_eq!(compose[1].name, "filtered");
    assert_eq!(compose[4].kind, B::WriteTexture(F::Rgba32Float));
}

/// Visibility stores previous minus current *projected* pixels. A positive
/// sample offset shifts projected geometry the opposite way. Cancel that
/// displacement once before RR applies its own jitter history.
const fn jitter_correction(current: [f32; 2], previous: [f32; 2]) -> [f32; 2] {
    [previous[0] - current[0], previous[1] - current[1]]
}

#[test]
fn stationary_surface_has_zero_sdk_motion_across_camera_jitter() {
    let current = [0.25, -0.375];
    let previous = [-0.125, 0.25];
    let delta = jitter_correction(current, previous);
    for i in 0..2 {
        assert_eq!(current[i] - previous[i] + delta[i], 0.);
    }
}
