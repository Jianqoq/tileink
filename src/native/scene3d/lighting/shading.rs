//! Camera and lighting constants are separate from the material buffers.
//! Only a size change needs new storage, not an exposure or camera change.
use super::{Lighting, Mat4, NativeError, NativeSubmission, NativeTexture, Vec3, View, invalid};
use crate::{
    NativeContext, NativeShaderBatch, ShaderBinding, ShaderBindingKind as B, ShaderDispatch,
    ShaderKernel, ShaderPass, ShaderPipeline, ShaderResource, ShaderResourceKind as R,
    ShaderSources, ShaderTextureFormat as F,
};

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(in crate::native::scene3d) struct Uniforms {
    pub(in crate::native::scene3d) inverse: [[f32; 4]; 4],
    pub(in crate::native::scene3d) shadow: [[f32; 4]; 4],
    pub(in crate::native::scene3d) eye_exposure: [f32; 4],
    pub(in crate::native::scene3d) direction_bias: [f32; 4],
    pub(in crate::native::scene3d) intensity: [f32; 4],
    pub(super) dimensions: [u32; 4],
}

pub(in crate::native::scene3d) fn uniforms(
    camera: Mat4,
    view: View,
    light: Vec3,
    lighting: Lighting<'_>,
    [w, h]: [u32; 2],
) -> Result<Uniforms, NativeError> {
    let inverse = camera.inverse();
    let eye = view.camera.inverse().transform_point3(Vec3::ZERO);
    if !inverse.is_finite()
        || !eye.is_finite()
        || !lighting.exposure.is_finite()
        || lighting.exposure <= 0.
        || !(1..=64).contains(&lighting.samples)
        || !lighting
            .irradiance
            .to_array()
            .into_iter()
            .chain([lighting.environment_scale])
            .all(|v| (0.0..=65504.).contains(&v))
    {
        return Err(invalid("invalid HDR lighting, sample count or projection"));
    }
    let (shadow, bias) = if let Some(s) = lighting.shadow {
        (s.projection(light, [w, h])?, s.bias)
    } else {
        (Mat4::IDENTITY, -1.)
    };
    Ok(Uniforms {
        inverse: inverse.to_cols_array_2d(),
        shadow: shadow.to_cols_array_2d(),
        eye_exposure: eye.extend(lighting.exposure).to_array(),
        direction_bias: light.extend(bias).to_array(),
        intensity: lighting
            .irradiance
            .extend(lighting.environment_scale)
            .to_array(),
        dimensions: [w, h, lighting.samples, 0],
    })
}

pub(super) fn pipeline([w, h]: [u32; 2]) -> Result<ShaderPipeline, Box<dyn std::error::Error>> {
    // The math is shared source. Only the native texture and entry point
    // declarations differ, preventing drift between shading implementations.
    let common = include_str!("../../../shaders/lighting.hlsli");
    let sources = ShaderSources {
        hlsl: Some(include_str!("../../../shaders/lighting.hlsl").replace("/* SHADING */", common)),
        metal: Some(
            include_str!("../../../shaders/lighting.metal").replace("/* SHADING */", common),
        ),
    };
    let pass = |name, bindings: &[(u32, &str, B)]| -> Result<ShaderPass, crate::ShaderError> {
        let kernel = ShaderKernel::new(
            sources.clone(),
            name,
            [8, 8, 1],
            bindings
                .iter()
                .map(|&(slot, name, kind)| ShaderBinding {
                    slot,
                    name: name.into(),
                    kind,
                })
                .collect(),
        )?;
        Ok(ShaderPass {
            kernel,
            bindings: bindings
                .iter()
                .map(|&(slot, _, _)| (slot, slot as usize))
                .collect(),
            dispatch: ShaderDispatch::Groups([w.div_ceil(8), h.div_ceil(8), 1]),
        })
    };
    let uniform = B::Uniform(size_of::<Uniforms>() as u32);
    let shade = pass(
        "illuminate",
        &[
            (0, "lighting", uniform),
            (1, "base_map", B::Texture),
            (2, "surface_map", B::Texture),
            (3, "camera_depth", B::Texture),
            (4, "shadow_depth", B::Texture),
            (5, "sky_map", B::Texture),
            (6, "radiance", B::WriteTexture(F::Rgba16Float)),
        ],
    )?;
    let tone = pass(
        "tone_map",
        &[
            (0, "lighting", uniform),
            (6, "hdr_map", B::Texture),
            (7, "output_map", B::WriteTexture(F::Rgba8Unorm)),
        ],
    )?;
    let rgba = R::Texture(F::Rgba8Unorm);
    let hdr = R::Texture(F::Rgba16Float);
    let resources = [R::Buffer, rgba, rgba, rgba, rgba, rgba, hdr, rgba]
        .into_iter()
        .enumerate()
        .map(|(index, kind)| ShaderResource::External { index, kind })
        .collect();
    Ok(ShaderPipeline::new(resources, vec![shade, tone])?)
}

pub(super) fn submit(
    ctx: &NativeContext,
    pipeline: &ShaderPipeline,
    inputs: &[&NativeTexture],
    hdr: &NativeTexture,
    output: &NativeTexture,
    params: &Uniforms,
    post: &mut super::super::aa::Post,
) -> Result<NativeSubmission, NativeError> {
    let mut batch = NativeShaderBatch::new(ctx);
    let frame = batch.buffer(bytemuck::bytes_of(params).to_vec())?;
    let base = batch.import_texture(inputs[0])?;
    let surface = batch.import_texture(inputs[1])?;
    let depth = batch.import_texture(inputs[2])?;
    let shadow = if inputs.len() == 5 {
        batch.import_texture(inputs[3])?
    } else {
        depth
    };
    let sky = batch.import_texture(inputs[inputs.len() - 1])?;
    // The first pass fully overwrites the private float attachment, including
    // uncovered pixels. A regular import would require prior initialization.
    let hdr = crate::NativeShaderResource(
        batch
            .batch
            .import_texture_inner(hdr, false)
            .map_err(NativeError::Recording)?,
    );
    let color = batch.import_texture(post.destination(output))?;
    batch.record(
        pipeline,
        &[frame, base, surface, depth, shadow, sky, hdr, color],
    )?;
    post.record(
        &mut batch,
        color,
        super::super::aa::Depth::External(depth),
        output,
        None,
    )?;
    let receipt = batch.submit()?;
    post.accepted(None);
    Ok(receipt)
}
