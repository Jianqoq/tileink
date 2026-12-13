//! One graph per combination of optional attachments. Intermediates are
//! reused across frames of this view and completely overwritten in queue order.
use super::{Key, Params};
use crate::{
    ShaderBinding, ShaderBindingKind as B, ShaderDispatch, ShaderKernel, ShaderPass,
    ShaderPipeline, ShaderResource, ShaderResourceKind as R, ShaderSources,
    ShaderTextureFormat as F,
};

pub(super) fn build(size: [u32; 2], k: Key) -> Result<ShaderPipeline, crate::ShaderError> {
    let common = include_str!("../../../../shaders/effects.hlsli")
        .replace(
            "/* DISPLAY */",
            include_str!("../../../../shaders/layers.hlsli"),
        )
        .replace(
            "/* LENS */",
            concat!(
                include_str!("../../../../shaders/motion.hlsli"),
                "\n",
                include_str!("../../../../shaders/lens.hlsli")
            ),
        );
    let src = ShaderSources {
        hlsl: Some(
            include_str!("../../../../shaders/effects.hlsl").replace("/* COMMON */", &common),
        ),
        metal: Some(
            include_str!("../../../../shaders/effects.metal").replace("/* COMMON */", &common),
        ),
    };
    let color = R::Texture(F::Rgba8Unorm);
    let hdr = R::Texture(F::Rgba16Float);
    let mut kinds = vec![R::Buffer, hdr, color, color];
    if k.lighting() {
        kinds.push(color);
    }
    let motion = kinds.len();
    if k.velocity() {
        kinds.extend([color, R::Buffer, if k.warp { hdr } else { color }]);
    }
    let mut textures: Vec<_> = kinds
        .into_iter()
        .enumerate()
        .map(|(index, kind)| ShaderResource::External { index, kind })
        .collect();
    let mut temp = || {
        let index = textures.len();
        textures.push(ShaderResource::External { index, kind: hdr });
        index
    };
    let mut passes = Vec::new();
    let mut pass = |entry, bindings: &[(u32, &str, B, usize)]| -> Result<(), crate::ShaderError> {
        let mut list = bindings.to_vec();
        list.insert(0, (0, "params", B::Uniform(size_of::<Params>() as u32), 0));
        let kernel = ShaderKernel::new(
            src.clone(),
            entry,
            [8, 8, 1],
            list.iter()
                .map(|&(slot, name, kind, _)| ShaderBinding {
                    slot,
                    name: name.into(),
                    kind,
                })
                .collect(),
        )?;
        passes.push(ShaderPass {
            kernel,
            bindings: list
                .iter()
                .map(|&(slot, _, _, index)| (slot, index))
                .collect(),
            dispatch: ShaderDispatch::Groups([size[0].div_ceil(8), size[1].div_ceil(8), 1]),
        });
        Ok(())
    };
    let t = B::Texture;
    let write = B::WriteTexture(F::Rgba16Float);
    let mut scene = 1;
    if k.lighting() {
        scene = temp();
        pass(
            "illuminate",
            &[
                (1, "scene_map", t, 1),
                (2, "depth_map", t, 2),
                (3, "normal_map", t, 4),
                (4, "hdr_out", write, scene),
            ],
        )?;
    }
    let mut glow = scene;
    if k.bloom {
        glow = temp();
        pass(
            "bright_rows",
            &[(1, "scene_map", t, scene), (4, "hdr_out", write, glow)],
        )?;
    }
    let mut last = vec![
        (1, "scene_map", t, scene),
        (2, "depth_map", t, 2),
        (5, "glow_map", t, glow),
        (6, "final_out", B::WriteTexture(F::Rgba8Unorm), 3),
    ];
    let entry = if k.velocity() {
        last.extend([
            (7, "id_map", t, motion),
            (8, "transforms", B::ReadBuffer, motion + 1),
            (9, "pose_delta", t, motion + 2),
        ]);
        "expose_motion"
    } else {
        "expose"
    };
    pass(entry, &last)?;
    ShaderPipeline::new(textures, passes)
}
