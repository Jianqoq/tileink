//! Separate entry points keep inactive AA resources out of each pipeline layout.
use super::{AntiAliasing, Params};
use crate::{
    ShaderBinding, ShaderBindingKind as B, ShaderDispatch, ShaderKernel, ShaderPass,
    ShaderPipeline, ShaderResource, ShaderResourceKind as R, ShaderSources,
    ShaderTextureFormat as F,
};

pub(super) fn build(
    [w, h]: [u32; 2],
    mode: AntiAliasing,
) -> Result<ShaderPipeline, Box<dyn std::error::Error>> {
    build_with_warp([w, h], mode, false)
}
pub(super) fn build_with_warp(
    [w, h]: [u32; 2],
    mode: AntiAliasing,
    warp: bool,
) -> Result<ShaderPipeline, Box<dyn std::error::Error>> {
    let common = include_str!("../../../shaders/reconstruct.hlsli")
        .replace(
            "/* SMAA */",
            include_str!("../../../shaders/smaa/weights.hlsli"),
        )
        .replace(
            "/* TAA */",
            concat!(
                include_str!("../../../shaders/motion.hlsli"),
                "\n",
                include_str!("../../../shaders/temporal.hlsli")
            ),
        );
    let detail = include_str!("../../../shaders/temporal_detail.hlsli");
    let sources = ShaderSources {
        hlsl: Some(
            include_str!("../../../shaders/reconstruct.hlsl")
                .replace("/* COMMON */", &common)
                .replace("/* DETAIL */", detail),
        ),
        metal: Some(
            include_str!("../../../shaders/reconstruct.metal")
                .replace("/* COMMON */", &common)
                .replace("/* DETAIL */", detail),
        ),
    };
    let mut resources = vec![R::Buffer, R::Texture(F::Rgba8Unorm)];
    let mut passes = Vec::new();
    let write = B::WriteTexture(F::Rgba8Unorm);
    let mut pass = |entry, bindings: &[(u32, &str, B)]| -> Result<(), crate::ShaderError> {
        let mut bindings = bindings.to_vec();
        bindings.insert(0, (0, "params", B::Uniform(size_of::<Params>() as u32)));
        let kernel = ShaderKernel::new(
            sources.clone(),
            entry,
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
        passes.push(ShaderPass {
            kernel,
            bindings: bindings.iter().map(|&(s, _, _)| (s, s as usize)).collect(),
            dispatch: ShaderDispatch::Groups([w.div_ceil(8), h.div_ceil(8), 1]),
        });
        Ok(())
    };
    match mode {
        AntiAliasing::Off => unreachable!("no filter requested"),
        AntiAliasing::Fxaa => {
            resources.push(R::Texture(F::Rgba8Unorm));
            pass(
                "spatial",
                &[(1, "current_map", B::Texture), (2, "spatial_out", write)],
            )?;
        }
        AntiAliasing::Smaa => {
            resources.extend([R::Texture(F::Rgba8Unorm); 4]);
            pass(
                "detect_edges",
                &[(1, "current_map", B::Texture), (2, "edge_out", write)],
            )?;
            pass(
                "calculate_weights",
                &[
                    (2, "edge_map", B::Texture),
                    (3, "lookup_map", B::Texture),
                    (4, "weight_out", write),
                ],
            )?;
            pass(
                "blend_neighbors",
                &[
                    (1, "current_map", B::Texture),
                    (4, "weight_map", B::Texture),
                    (5, "blend_out", write),
                ],
            )?;
        }
        AntiAliasing::Taa | AntiAliasing::Tsr | AntiAliasing::Tsr2 => {
            resources.extend([R::Texture(F::Rgba8Unorm); 5]);
            resources.extend([
                R::Buffer,
                R::Texture(F::Rgba8Unorm),
                R::Texture(if warp { F::Rgba16Float } else { F::Rgba8Unorm }),
                R::Texture(F::Rgba8Unorm),
                R::Texture(F::Rgba8Unorm),
            ]);
            let mut inputs = vec![
                (1, "current_map", B::Texture),
                (2, "depth_map", B::Texture),
                (3, "history_map", B::Texture),
                (4, "prior_depth", B::Texture),
                (5, "object_map", B::Texture),
                (6, "prior_objects", B::Texture),
                (7, "transforms", B::ReadBuffer),
                (8, "temporal_out", write),
                (9, "pose_delta", B::Texture),
                (10, "prior_features", B::Texture),
                (11, "features_out", write),
            ];
            let entry = if matches!(mode, AntiAliasing::Tsr | AntiAliasing::Tsr2) {
                resources.extend([R::Texture(F::Rgba8Unorm); 3]);
                inputs.extend([
                    (12, "detail_history", B::Texture),
                    (13, "detail_out", write),
                    (14, "native_out", write),
                ]);
                "temporal_detail"
            } else {
                "temporal"
            };
            pass(entry, &inputs)?;
        }
    }
    Ok(ShaderPipeline::new(
        resources
            .into_iter()
            .enumerate()
            .map(|(index, kind)| ShaderResource::External { index, kind })
            .collect(),
        passes,
    )?)
}
