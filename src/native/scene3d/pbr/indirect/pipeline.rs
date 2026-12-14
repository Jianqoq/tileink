use super::{CANDIDATE, INDEXED_ARGS_BYTES, INSTANCE_BYTES, Result, WINDOW};
use crate::{
    ShaderBinding, ShaderBindingKind as B, ShaderDispatch, ShaderKernel, ShaderPass,
    ShaderPipeline, ShaderResource, ShaderResourceKind as R, ShaderSources, ShaderTextureFormat,
};
// One record stores sixteen maxima and their parent. The second pass
// reduces the 16 px cells into 64 and 256 px cells for wide bounds.
fn levels([w, h]: [u32; 2]) -> impl Iterator<Item = (&'static str, [u32; 3])> {
    [("reduce_depth", 16), ("reduce_coarse", 256)]
        .into_iter()
        .filter(move |&(_, span)| span == 16 || w.max(h) > 64)
        .map(move |(entry, span)| (entry, [w.div_ceil(span), h.div_ceil(span), 1]))
}
pub(in crate::native::scene3d::pbr) fn hierarchy_bytes(size: [u32; 2]) -> usize {
    levels(size)
        .map(|(_, [x, y, _])| x as usize * y as usize * 17 * 4)
        .sum()
}

pub(in crate::native::scene3d::pbr) fn build(
    groups: u32,
    hierarchy: bool,
    [w, h]: [u32; 2],
    meshlets: bool,
    feedback: bool,
    planes: u32,
) -> Result<ShaderPipeline> {
    let mut resources = vec![R::Buffer; 3];
    let mut passes = vec![];
    if hierarchy {
        resources.extend([R::Texture(ShaderTextureFormat::Rgba8Unorm), R::Buffer]);
        for (entry, groups) in levels([w, h]) {
            let kernel = ShaderKernel::new(
                ShaderSources {
                    hlsl: Some(include_str!("../../../../shaders/hiz.hlsl").into()),
                    metal: None,
                },
                entry,
                [8, 8, 1],
                vec![
                    ShaderBinding {
                        slot: 0,
                        name: "z_map".into(),
                        kind: B::Texture,
                    },
                    ShaderBinding {
                        slot: 1,
                        name: "pyramid".into(),
                        kind: B::ReadWriteBuffer,
                    },
                ],
            )?;
            passes.push(ShaderPass {
                kernel,
                bindings: vec![(0, 3), (1, 4)],
                dispatch: ShaderDispatch::Groups(groups),
            });
        }
    }
    let mut layout = vec![
        ("candidates", B::ReadBuffer),
        ("visible", B::ReadWriteBuffer),
        ("params", B::ReadBuffer),
    ];
    let mut bindings = vec![(0, 0), (1, 1), (2, 2)];
    if hierarchy {
        layout.push(("hierarchy", B::ReadBuffer));
        bindings.push((3, 4));
    }
    if feedback {
        bindings.push((4, resources.len()));
        layout.push(("requests", B::ReadWriteBuffer));
        resources.push(R::Buffer);
    }
    let hlsl = format!(
        "#define FEEDBACK {}\n#define MESHLETS {}\n#define WINDOW {WINDOW}\n#define STRIDE {INSTANCE_BYTES}\n#define CANDIDATE {CANDIDATE}\n#define ARG_BYTES {INDEXED_ARGS_BYTES}\n#define HIZ {}\n{}",
        u8::from(feedback),
        u8::from(meshlets),
        u8::from(hierarchy),
        include_str!("../../../../shaders/visibility.hlsl").replace(
            "/* PROJECTED */",
            include_str!("../../../../shaders/projected.hlsli")
        )
    );
    let kernel = ShaderKernel::new(
        ShaderSources {
            hlsl: Some(hlsl),
            metal: None,
        },
        "compact",
        [WINDOW as u32, 1, 1],
        layout
            .into_iter()
            .enumerate()
            .map(|(i, (name, kind))| ShaderBinding {
                slot: bindings[i].0,
                name: name.into(),
                kind,
            })
            .collect(),
    )?;
    passes.push(ShaderPass {
        kernel,
        bindings,
        dispatch: ShaderDispatch::Groups([groups, planes, 1]),
    });
    Ok(ShaderPipeline::new(
        resources
            .into_iter()
            .enumerate()
            .map(|(index, kind)| ShaderResource::External { index, kind })
            .collect(),
        passes,
    )?)
}
