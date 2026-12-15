use crate::{
    ShaderBinding, ShaderBindingKind as B, ShaderDispatch, ShaderKernel, ShaderPass,
    ShaderPipeline, ShaderResource, ShaderResourceKind as R, ShaderSources,
    ShaderTextureFormat as F,
};
pub(super) fn build(count: u32) -> Result<ShaderPipeline, crate::ShaderError> {
    let load = |s: &str| {
        s.replace(
            "/* TRACE */",
            concat!(
                include_str!("../../../../../shaders/probe_visibility.hlsli"),
                "\n",
                include_str!("../../../../../shaders/query.hlsli")
            ),
        )
        .replace(
            "/* RAYS */",
            include_str!("../../../../../shaders/probe_ray.hlsli"),
        )
        .replace(
            "/* INTEGRATE */",
            include_str!("../../../../../shaders/probe_integrate.hlsli"),
        )
    };
    let src = ShaderSources {
        hlsl: Some(load(include_str!("../../../../../shaders/probe.hlsl"))),
        metal: Some(load(include_str!("../../../../../shaders/probe.metal"))),
    };
    let tex = R::Texture(F::Rgba32Float);
    let pass =
        |name, dim, groups, args: &[(u32, &str, B, usize)]| -> Result<_, crate::ShaderError> {
            let kernel = ShaderKernel::new(
                src.clone(),
                name,
                dim,
                args.iter()
                    .map(|&(slot, name, kind, _)| ShaderBinding {
                        slot,
                        name: name.into(),
                        kind,
                    })
                    .collect(),
            )?;
            Ok(ShaderPass {
                kernel,
                bindings: args.iter().map(|&(k, _, _, i)| (k, i)).collect(),
                dispatch: ShaderDispatch::Groups(groups),
            })
        };
    ShaderPipeline::new(
        [
            R::Buffer,
            R::Buffer,
            R::Buffer,
            R::Buffer,
            tex,
            tex,
            tex,
            R::Buffer,
        ]
        .into_iter()
        .enumerate()
        .map(|(index, kind)| ShaderResource::External { index, kind })
        .collect(),
        vec![
            pass(
                "trace_probes",
                [64, 1, 1],
                [6, count, 1],
                &[
                    (0, "cfg", B::Uniform(64), 0),
                    (1, "objects", B::ReadBuffer, 1),
                    (2, "nodes", B::ReadBuffer, 2),
                    (3, "faces", B::ReadBuffer, 3),
                    (4, "history", B::Texture, 4),
                    (5, "results", B::WriteTexture(F::Rgba32Float), 5),
                    (7, "direct_hits", B::ReadWriteBuffer, 7),
                ],
            )?,
            pass(
                "integrate_probes",
                [8, 4, 1],
                [13, count, 1],
                &[
                    (6, "incident", B::Texture, 5),
                    (5, "results", B::WriteTexture(F::Rgba32Float), 6),
                ],
            )?,
        ],
    )
}
