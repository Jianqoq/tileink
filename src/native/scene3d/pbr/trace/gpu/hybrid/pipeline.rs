use crate::{
    ShaderBinding, ShaderBindingKind as B, ShaderDispatch, ShaderKernel, ShaderPass,
    ShaderPipeline, ShaderResource, ShaderResourceKind as R, ShaderSources,
    ShaderTextureFormat as F,
};
#[allow(
    clippy::fn_params_excessive_bools,
    reason = "independent shader specializations determine resource bindings"
)]
pub(super) fn build(
    [w, h]: [u32; 2],
    hardware: bool,
    packed: bool,
    rr: bool,
    water: bool,
) -> Result<ShaderPipeline, crate::ShaderError> {
    let load = |input: &str| {
        let code = input
            .replace("NORMAL_FORMAT", if packed { "rgb10a2" } else { "rgba16f" })
            .replace(
                "/* RAY LIB */",
                concat!(
                    "#define OPTICAL_PATH 1\n",
                    include_str!("../../../../../../shaders/query.hlsli"),
                    "\n",
                    include_str!("../../../../../../shaders/path_bsdf.hlsli"),
                    "\n",
                    include_str!("../../../../../../shaders/camera_depth.hlsli"),
                    "\n",
                    include_str!("../../../../../../shaders/ray_pack.hlsli"),
                    "\n",
                    include_str!("../../../../../../shaders/hybrid.hlsli"),
                    "\n#ifdef TRACED_WATER\n#define FETCH READ\n",
                    include_str!("../../../../../../shaders/wave_sampling.hlsli"),
                    "\n#endif\n"
                ),
            )
            .replace(
                "/* TRACE */",
                include_str!("../../../../../../shaders/hybrid_trace.hlsli"),
            );
        let mut defines = String::new();
        if hardware {
            defines.push_str("#define INLINE_RAYS 1\n");
        }
        if rr {
            defines.push_str("#define RECONSTRUCT_HDR 1\n");
        }
        if water {
            defines.push_str("#define TRACED_WATER 1\n");
        }
        defines.push_str(&code);
        defines
    };
    let src = ShaderSources {
        hlsl: Some(load(include_str!("../../../../../../shaders/hybrid.hlsl"))),
        metal: Some(load(include_str!("../../../../../../shaders/hybrid.metal"))),
    };
    let color = R::Texture(F::Rgba8Unorm);
    let hdr = R::Texture(F::Rgba16Float);
    let normal = if packed {
        F::Rgb10a2Unorm
    } else {
        F::Rgba16Float
    };
    let write = B::WriteTexture(F::Rgba16Float);
    let mut kinds = vec![
        R::Buffer,
        R::Buffer,
        if hardware { R::Acceleration } else { R::Buffer },
        R::Buffer,
        color,
        color,
        hdr,
        R::Texture(normal),
        hdr,
        hdr,
        hdr,
        hdr,
    ];
    let mut args = vec![
        ("cfg", B::Uniform(31 * 16)),
        ("objects", B::ReadBuffer),
        (
            "nodes",
            if hardware {
                B::Acceleration
            } else {
                B::ReadBuffer
            },
        ),
        ("faces", B::ReadBuffer),
        ("depth", B::Texture),
        ("normals", B::Texture),
        ("velocities", write),
        ("directions", B::WriteTexture(normal)),
        ("view_depth", write),
        ("penumbra", write),
        ("diffuse_light", write),
        ("specular_light", write),
    ];
    if rr {
        kinds.extend([hdr, hdr]);
        args.extend([("spec_hit", write), ("diff_hit", write)]);
    }
    if water {
        kinds.push(R::Texture(F::Rgba32Float));
        args.push(("waves", B::Texture));
    }
    let kernel = ShaderKernel::new(
        src,
        "secondary",
        [8, 8, 1],
        args.into_iter()
            .enumerate()
            .map(|(i, (name, kind))| ShaderBinding {
                slot: i as u32,
                name: name.into(),
                kind,
            })
            .collect(),
    )?;
    let bindings = (0..kinds.len()).map(|i| (i as u32, i)).collect();
    ShaderPipeline::new(
        kinds
            .into_iter()
            .enumerate()
            .map(|(index, kind)| ShaderResource::External { index, kind })
            .collect(),
        vec![ShaderPass {
            kernel,
            bindings,
            dispatch: ShaderDispatch::Groups([w.div_ceil(8), h.div_ceil(8), 1]),
        }],
    )
}
