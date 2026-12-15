//! One graph per combination of optional attachments. Intermediates are
//! reused across frames of this view and completely overwritten in queue order.
use super::{Key, Params};
use crate::{
    ShaderBinding, ShaderBindingKind as B, ShaderDispatch, ShaderKernel, ShaderPass,
    ShaderPipeline, ShaderResource, ShaderResourceKind as R, ShaderSources,
    ShaderTextureFormat as F,
};

pub(super) fn build(
    size: [u32; 2],
    k: Key,
    light_only: bool,
) -> Result<ShaderPipeline, crate::ShaderError> {
    let src = sources();
    let color = R::Texture(F::Rgba8Unorm);
    let hdr = R::Texture(F::Rgba16Float);
    let illuminate = k.lighting() && (!k.reconstruct() || light_only);
    let coverage = k.reconstruct() && !light_only;
    let scaled = coverage && k.plan.active();
    let mut kinds = vec![R::Buffer, hdr, color, if light_only { hdr } else { color }];
    if coverage {
        kinds.push(hdr);
        if scaled {
            kinds.extend([color, hdr]);
        }
    }
    if illuminate {
        let env = if k.sky {
            R::Texture(F::Rgba32Float)
        } else {
            color
        };
        kinds.extend([color, env, hdr, env, color, env, hdr]);
        if k.volume.is_some() {
            kinds.push(hdr);
        }
    }
    let motion = kinds.len();
    if k.velocity() && !light_only && !scaled {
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
    if illuminate {
        scene = if light_only { 3 } else { temp() };
        pass(
            "illuminate",
            &[
                (1, "scene_map", t, 1),
                (2, "depth_map", t, 2),
                (3, "normal_map", t, 4),
                (10, "sky_map", t, 5),
                (11, "shadow_map", t, 6),
                (12, "waves_map", t, 7),
                (13, "mirror_map", t, 8),
                (14, "cloud_map", t, 9),
                (15, "ray_map", t, 10),
                (5, "glow_map", t, if k.volume.is_some() { 11 } else { 1 }),
                (4, "hdr_out", write, scene),
            ],
        )?;
    }
    if light_only {
        return ShaderPipeline::new(textures, passes);
    }
    if coverage {
        scene = temp();
        let mut guides = vec![
            (1, "scene_map", t, 1),
            (3, "normal_map", t, 4),
            (4, "hdr_out", write, scene),
        ];
        let restore = if scaled {
            guides.extend([
                (2, "depth_map", t, 2),
                (6, "final_out", B::WriteTexture(F::Rgba8Unorm), 5),
            ]);
            "restore_scaled"
        } else {
            "restore_coverage"
        };
        pass(restore, &guides)?;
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
        (2, "depth_map", t, if scaled { 5 } else { 2 }),
        (5, "glow_map", t, glow),
        (6, "final_out", B::WriteTexture(F::Rgba8Unorm), 3),
    ];
    let entry = if k.velocity() && !light_only && !scaled {
        last.extend([
            (7, "id_map", t, motion),
            (8, "transforms", B::ReadBuffer, motion + 1),
            (9, "pose_delta", t, motion + 2),
        ]);
        "expose_motion"
    } else if scaled {
        last.push((9, "pose_delta", t, 6));
        "expose_scaled"
    } else {
        "expose"
    };
    pass(entry, &last)?;
    ShaderPipeline::new(textures, passes)
}

pub(super) fn sources() -> ShaderSources {
    let mut common = include_str!("../../../../shaders/effects.hlsli")
        .replace(
            "/* ENVIRONMENT */",
            include_str!("../../../../shaders/environment_lookup.hlsli"),
        )
        .replace(
            "/* HEIGHT FOG */",
            include_str!("../../../../shaders/height_fog.hlsli"),
        )
        .replace(
            "/* OCEAN */",
            concat!(
                include_str!("../../../../shaders/wave_sampling.hlsli"),
                "\n",
                include_str!("../../../../shaders/ocean.hlsli")
            ),
        )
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
    common.push_str(concat!(
        "\n",
        include_str!("../../../../shaders/froxel.hlsli")
    ));
    ShaderSources {
        hlsl: Some(
            include_str!("../../../../shaders/effects.hlsl")
                .replace("/* COMMON */", &common)
                .replace(
                    "/* COLUMN */",
                    include_str!("../../../../shaders/froxel_column.hlsli"),
                ),
        ),
        metal: Some(
            include_str!("../../../../shaders/effects.metal")
                .replace("/* COMMON */", &common)
                .replace(
                    "/* COLUMN */",
                    include_str!("../../../../shaders/froxel_column.hlsli"),
                ),
        ),
    }
}
