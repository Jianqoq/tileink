//! A single binding list generates native declarations and the reflection
//! contract. Unused features do not introduce dummy textures.
use super::super::super::invalid;
use super::super::{Sequence, gpu, shader};
use crate::{
    NativeError, ShaderBindingKind as B, ShaderPipeline, ShaderResourceKind as R, ShaderSources,
    ShaderTextureFormat as F,
};
use std::fmt::Write;

pub(super) const RECORDS: &str = concat!(
    include_str!("../../../../shaders/sampling/bindings.hlsli"),
    include_str!("../../../../shaders/sampling/restir/connect.hlsli"),
    include_str!("../../../../shaders/sampling/restir/records.hlsli")
);
pub(super) const RESAMPLE: &str = concat!(
    include_str!("../../../../shaders/sampling/restir/resample.hlsli"),
    include_str!("../../../../shaders/sampling/restir/neighbor.hlsli")
);
const FORMAT: F = F::Rgba32Float;
pub(super) enum Stage {
    Prepare,
    Initial,
    Temporal(bool),
    Spatial(bool),
    Duplication,
}
impl Stage {
    pub fn build(self, size: [u32; 2]) -> Result<ShaderPipeline, NativeError> {
        let mut inputs = Vec::new();
        let mut input = |s| inputs.push(s);
        let (stage, feature) = match self {
            Self::Prepare => {
                input("raw_data");
                (0, false)
            }
            Self::Initial => {
                input("raw_data");
                input("atlas");
                (1, false)
            }
            Self::Temporal(dup) => {
                for name in ["raw_data", "atlas", "src", "old_atlas", "old_src"] {
                    input(name);
                }
                if dup {
                    input("dup_map");
                }
                (2, dup)
            }
            Self::Spatial(paired) => {
                input("atlas");
                input("src");
                if paired {
                    input("deltas");
                }
                (3, paired)
            }
            Self::Duplication => {
                input("src");
                (4, false)
            }
        };
        let prelude = format!(
            "#define TI_SPARSE 0\n#define TI_STAGE {stage}\n#define TI_EXTRA {}\n{}\n{}\n{}\n{}\n",
            u8::from(feature),
            Sequence::Pcg.shader_library(),
            shader::HISTORY,
            RECORDS,
            RESAMPLE
        );
        let groups = if stage == 4 {
            "float2 lineage[576];"
        } else {
            ""
        };
        kernel(
            size,
            &inputs,
            &prelude,
            groups,
            include_str!("../../../../shaders/sampling/restir/dispatch.hlsli"),
        )
    }
}

pub(crate) fn kernel(
    size: [u32; 2],
    inputs: &[&'static str],
    prelude: &str,
    groups: &str,
    body: &str,
) -> Result<ShaderPipeline, NativeError> {
    indexed_kernel(
        size,
        inputs,
        prelude,
        groups,
        body,
        super::super::scene::Layout::default(),
    )
}
pub(in crate::native::scene3d::sampling) fn indexed_kernel(
    size: [u32; 2],
    inputs: &[&'static str],
    prelude: &str,
    groups: &str,
    body: &str,
    descriptors: super::super::scene::Layout,
) -> Result<ShaderPipeline, NativeError> {
    configured_kernel(size, inputs, prelude, groups, body, descriptors, false)
}

pub(super) fn configured_kernel(
    size: [u32; 2],
    inputs: &[&'static str],
    prelude: &str,
    groups: &str,
    body: &str,
    descriptors: super::super::scene::Layout,
    anchors: bool,
) -> Result<ShaderPipeline, NativeError> {
    // Match the optional final uint4 of TiConfig on both backends.
    if descriptors.masks + descriptors.pages > 14 {
        return Err(invalid(
            "combined opacity and material pages exceed the texture range",
        ));
    }
    let mut slots = vec![(0, "settings", B::Uniform(if anchors { 112 } else { 96 }))];
    let mut kinds = vec![R::Buffer];
    let mut input = |name: &'static str| {
        let (kind, binding) = match name {
            "mesh_buffers" => (R::Acceleration, B::GeometryTable(descriptors.meshes)),
            "opacity_maps" => (
                R::TextureTable(descriptors.masks),
                B::TextureTable(descriptors.masks),
            ),
            "path_maps" => (
                R::TextureTable(descriptors.pages),
                B::TextureTable(descriptors.pages),
            ),
            "next_queue" | "path_state" | "launch" => (R::Buffer, B::ReadWriteBuffer),
            "scene_as" => (R::Acceleration, B::Acceleration),
            "path_table" | "raw_data" | "objects" | "worklist" | "feedback_config" => {
                (R::Buffer, B::ReadBuffer)
            }
            "feedback_out" => (R::Texture(FORMAT), B::WriteTexture(FORMAT)),
            "deltas" | "ti_mask" => (R::Texture(F::Rgba8Unorm), B::Texture),
            _ => (R::Texture(FORMAT), B::Texture),
        };
        slots.push((
            match name {
                "opacity_maps" => 16,
                "path_maps" => 16 + descriptors.masks,
                "path_table" => 15,
                "mesh_buffers" => 30,
                _ => slots.len() as u32,
            },
            name,
            binding,
        ));
        kinds.push(kind);
    };
    for name in inputs {
        input(name);
    }
    // Binding 16 names the entire opacity array on Vulkan, including
    // when the expanded sampler uses both result and history UAVs.
    let dst = slots.len() as u32;
    slots.push((
        if inputs.contains(&"path_table") {
            (17..30)
                .rev()
                .find(|s| !slots.iter().any(|(i, _, _)| i == s))
                .unwrap_or(0)
        } else if dst == 16 {
            17
        } else {
            dst
        },
        "dst",
        B::WriteTexture(FORMAT),
    ));
    kinds.push(R::Texture(FORMAT));
    // Inline queries require globally declared resources before their helpers.
    let (header, functions) = prelude
        .split_once("// TI_SCENE_FUNCTIONS")
        .unwrap_or((prelude, ""));
    let mut dx = header.to_owned();
    dx.push('\n');
    let mut metal = format!(
        "#include <metal_stdlib>\nusing namespace metal;\n{prelude}\nkernel void restir_step(\n"
    );
    for (i, name, binding) in &slots {
        if let B::TextureTable(count) = binding {
            let flag = if *name == "path_maps" {
                "TI_PATH_IMAGES"
            } else {
                "TI_MASKS"
            };
            writeln!(
                dx,
                "#define {flag} 1\nTexture2D<float4> {name}[{count}]:register(t{i});"
            )
            .map_err(|_| invalid("opacity declaration"))?;
            continue;
        }
        if let B::GeometryTable(count) = binding {
            writeln!(dx, "ByteAddressBuffer {name}[{count}]:register(t{i});")
                .map_err(|_| invalid("mesh declaration"))?;
            continue;
        }
        let (hlsl, reg, msl, ty) = match binding {
            B::Uniform(_) => (
                "ConstantBuffer<TiConfig>",
                "b",
                "constant TiConfig&",
                "buffer",
            ),
            B::Acceleration => ("RaytracingAccelerationStructure", "t", "", ""),
            B::ReadWriteBuffer => ("RWByteAddressBuffer", "u", "", ""),
            B::ReadBuffer => ("ByteAddressBuffer", "t", "device const uint4*", "buffer"),
            B::Texture => (
                "Texture2D<float4>",
                "t",
                "texture2d<float,access::read>",
                "texture",
            ),
            B::WriteTexture(_) => (
                "#ifdef __spirv__\n[[vk::image_format(\"rgba32f\")]]\n#endif\nRWTexture2D<float4>",
                "u",
                "texture2d<float,access::write>",
                "texture",
            ),
            _ => unreachable!(),
        };
        writeln!(dx, "{hlsl} {name}:register({reg}{i});")
            .map_err(|_| invalid("shader declaration"))?;
        writeln!(metal, "{msl} {name} [[{ty}({i})]],")
            .map_err(|_| invalid("shader declaration"))?;
    }
    if descriptors.meshes != 0 && !descriptors.opacity {
        dx.push_str("#define TI_OPAQUE_SCENE 1\n");
    }
    dx.push_str(functions);
    dx.push('\n');
    for decl in groups.lines().filter(|s| !s.is_empty()) {
        if decl == "counter" {
            dx.push_str("groupshared uint counter;\n");
        } else {
            writeln!(dx, "groupshared {decl}").map_err(|_| invalid("shader declaration"))?;
        }
    }
    dx.push_str("[numthreads(8,8,1)] void restir_step(uint2 p:SV_DispatchThreadID,uint lane:SV_GroupIndex){\n");
    metal.push_str(
        "uint2 p [[thread_position_in_grid]],uint lane [[thread_index_in_threadgroup]]){\n",
    );
    for decl in groups.lines().filter(|s| !s.is_empty()) {
        if decl == "counter" {
            metal.push_str("threadgroup atomic_uint counter;\n");
        } else {
            writeln!(metal, "threadgroup {decl}").map_err(|_| invalid("shader declaration"))?;
        }
    }
    dx.push_str(body);
    metal.push_str(body);
    gpu::program(
        ShaderSources {
            hlsl: Some(dx),
            metal: (!inputs.contains(&"scene_as")).then_some(metal),
        },
        "restir_step",
        size,
        &kinds,
        slots,
    )
    .map_err(|e| invalid(&e.to_string()))
}
