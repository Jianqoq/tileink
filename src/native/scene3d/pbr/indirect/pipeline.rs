use super::{CANDIDATE, INDEXED_ARGS_BYTES, INSTANCE_BYTES, Result, WINDOW};
use crate::{
    ShaderBinding, ShaderBindingKind as B, ShaderDispatch, ShaderKernel, ShaderPass,
    ShaderPipeline, ShaderResource, ShaderResourceKind as R, ShaderSources, ShaderTextureFormat,
};
pub(super) fn build(groups: u32, hierarchy: bool, [w, h]: [u32; 2]) -> Result<ShaderPipeline> {
    let mut resources = vec![R::Buffer; 3];
    let mut passes = vec![];
    if hierarchy {
        resources.extend([R::Texture(ShaderTextureFormat::Rgba8Unorm), R::Buffer]);
        let kernel = ShaderKernel::new(
            ShaderSources {
                hlsl: Some(include_str!("../../../../shaders/hiz.hlsl").into()),
                metal: None,
            },
            "reduce_depth",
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
            dispatch: ShaderDispatch::Groups([w.div_ceil(16), h.div_ceil(16), 1]),
        });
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
    let hlsl = format!(
        "#define WINDOW {WINDOW}\n#define STRIDE {INSTANCE_BYTES}\n#define CANDIDATE {CANDIDATE}\n#define ARG_BYTES {INDEXED_ARGS_BYTES}\n#define HIZ {}\n{}",
        u8::from(hierarchy),
        include_str!("../../../../shaders/visibility.hlsl")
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
                slot: i as u32,
                name: name.into(),
                kind,
            })
            .collect(),
    )?;
    passes.push(ShaderPass {
        kernel,
        bindings,
        dispatch: ShaderDispatch::Groups([groups, 1, 1]),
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
