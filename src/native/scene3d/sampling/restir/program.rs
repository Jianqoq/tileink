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
    configured_kernel(size, inputs, prelude, groups, body, descriptors, 96)
}

pub(in crate::native::scene3d::sampling) enum Launch<'a> {
    Compute(&'a str),
    RayGeneration,
}
impl<'a> From<&'a str> for Launch<'a> {
    fn from(value: &'a str) -> Self {
        Self::Compute(value)
    }
}

// Declare the rotation and sky table layout together. Other sky
// consumers (e.g. the light tree build) don't sample directions.
pub(in crate::native::scene3d::sampling) fn lighting_kernel<'a>(
    size: [u32; 2],
    inputs: &[&'static str],
    prelude: &str,
    launch: impl Into<Launch<'a>>,
    body: &str,
    descriptors: super::super::scene::Layout,
) -> Result<ShaderPipeline, NativeError> {
    let prelude = format!("#define TI_HAS_SKY_ROTATION 1\n{prelude}");
    configured_kernel(size, inputs, &prelude, launch, body, descriptors, 128)
}

// Arrays occupy contiguous registers on DX12. Vulkan also requires
// unique binding numbers across resource types. Never reuse the geometry
// table at 30, the material buffer at 15, or a member of either image array.
fn free_registers(masks: u32, pages: u32) -> impl Iterator<Item = u32> {
    (1..15).chain(16 + (masks + pages).max(1)..30)
}
#[test]
fn wave_bindings_skip_material_and_mesh_slots() {
    let slots = free_registers(1, 2).collect::<Vec<_>>();
    assert_eq!(&slots[13..17], &[14, 19, 20, 21]);
    assert!(
        slots
            .iter()
            .all(|&i| i < 30 && i != 15 && !(16..19).contains(&i))
    );

    // An array interior can hold a UAV, never a fifteenth scalar SRV.
    // Exhaustion must be reported before a binding aliases settings at 0.
    let layout = super::super::scene::Layout {
        meshes: 1,
        masks: 1,
        pages: 13,
        opacity: true,
        clustered: false,
    };
    let mut names = vec!["opacity_maps", "path_maps"];
    names.extend([
        "a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l", "m", "n",
    ]);
    assert!(lighting_kernel([8, 8], &names, "", "", "", layout).is_ok());
    names.push("overflow");
    assert!(matches!(
        lighting_kernel([8, 8], &names, "", "", "", layout),
        Err(NativeError::Recording(e)) if e.to_string().contains("exceeds the binding range")
    ));
}

pub(super) fn configured_kernel<'a>(
    size: [u32; 2],
    inputs: &[&'static str],
    prelude: &str,
    launch: impl Into<Launch<'a>>,
    body: &str,
    descriptors: super::super::scene::Layout,
    settings_bytes: u32,
) -> Result<ShaderPipeline, NativeError> {
    let launch = launch.into();
    let groups = match launch {
        Launch::Compute(g) => g,
        Launch::RayGeneration => "",
    };
    // TiConfig can also carry geometry anchors or two sky parameter rows.
    if descriptors.masks + descriptors.pages > 14 {
        return Err(invalid(
            "combined opacity and material pages exceed the texture range",
        ));
    }
    let mut slots = vec![(0, "settings", B::Uniform(settings_bytes))];
    let mut kinds = vec![R::Buffer];
    let mut free = free_registers(descriptors.masks, descriptors.pages);
    // DX12 texture arrays consume consecutive t-registers but no
    // u-registers. Vulkan binds an array at its first binding only. The
    // interior slots can host the Local queue and surface UAVs on both APIs.
    let mut array_uavs = (17..16 + descriptors.masks)
        .chain(17 + descriptors.masks..16 + descriptors.masks + descriptors.pages);
    let local = inputs.contains(&"local_counts");
    let direct_filter = inputs.contains(&"rr_hdr") || inputs.contains(&"nrd_base");
    let exhausted = || invalid("scene shader exceeds the binding range");
    for &name in inputs {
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
            "next_queue" | "local_counts" | "path_state" | "launch" | "photon_grid"
            | "guide_slots" => (R::Buffer, B::ReadWriteBuffer),
            "scene_as" => (R::Acceleration, B::Acceleration),
            "path_table" | "raw_data" | "objects" | "worklist" | "feedback_config" => {
                (R::Buffer, B::ReadBuffer)
            }
            "rr_motion" | "rr_reflection" => {
                (R::Texture(F::Rg16Float), B::WriteTexture(F::Rg16Float))
            }
            "rr_depth" | "rr_diffuse" | "rr_specular" => {
                (R::Texture(F::R32Float), B::WriteTexture(F::R32Float))
            }
            "nrd_normal" => (
                R::Texture(F::Rgb10a2Unorm),
                B::WriteTexture(F::Rgb10a2Unorm),
            ),
            "surface_nr" | "surface_base" | "surface_f0" | "rr_hdr" | "nrd_motion"
            | "nrd_depth" | "nrd_base" | "nrd_diffuse" | "nrd_specular" => {
                (R::Texture(F::Rgba16Float), B::WriteTexture(F::Rgba16Float))
            }
            "film_signals" | "optical_guides" => (R::Texture(FORMAT), B::ReadWriteTexture(FORMAT)),
            "feedback_out" | "secondary_out" | "guide_out" | "moments_out" | "cost_out" => {
                (R::Texture(FORMAT), B::WriteTexture(FORMAT))
            }
            "deltas" | "ti_mask" | "raster_ids" => (R::Texture(F::Rgba8Unorm), B::Texture),
            _ => (R::Texture(FORMAT), B::Texture),
        };
        slots.push((
            match name {
                "opacity_maps" => 16,
                "path_maps" => 16 + descriptors.masks,
                "path_table" => 15,
                "mesh_buffers" => 30,
                "path_state" | "local_counts" | "surface_nr" | "surface_base" | "surface_f0"
                    if local =>
                {
                    array_uavs
                        .next()
                        .or_else(|| free.next())
                        .ok_or_else(exhausted)?
                }
                _ if direct_filter
                    && matches!(
                        binding,
                        B::ReadWriteBuffer | B::WriteTexture(_) | B::ReadWriteTexture(_)
                    ) =>
                {
                    array_uavs
                        .next()
                        .or_else(|| free.next())
                        .ok_or_else(exhausted)?
                }
                _ => free.next().ok_or_else(exhausted)?,
            },
            name,
            binding,
        ));
        kinds.push(kind);
    }
    // A full table plus blue noise can consume the last scalar slot.
    // The output is also a UAV, so it may use an array interior.
    let dst = free
        .next()
        .or_else(|| array_uavs.next())
        .ok_or_else(exhausted)?;
    // Only the NRD suffix loads the pending primary's exact albedo
    // and roughness before replacing the same pixel with radiance.
    let output = if inputs.contains(&"nrd_base") && local && !inputs.contains(&"nrd_motion") {
        B::ReadWriteTexture(FORMAT)
    } else {
        B::WriteTexture(FORMAT)
    };
    slots.push((dst, "dst", output));
    kinds.push(R::Texture(FORMAT));
    // Inline queries require globally declared resources before their helpers.
    let (header, functions) = prelude
        .split_once("// TI_SCENE_FUNCTIONS")
        .unwrap_or((prelude, ""));
    let mut dx = header.to_owned();
    if descriptors.clustered {
        dx.push_str("\n#define TI_CLUSTERED_BLAS 1\n");
    }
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
            B::WriteTexture(F::Rg16Float) => (
                "#ifdef __spirv__\n[[vk::image_format(\"rg16f\")]]\n#endif\nRWTexture2D<float2>",
                "u",
                "texture2d<half,access::write>",
                "texture",
            ),
            B::WriteTexture(F::R32Float) => (
                "#ifdef __spirv__\n[[vk::image_format(\"r32f\")]]\n#endif\nRWTexture2D<float>",
                "u",
                "texture2d<float,access::write>",
                "texture",
            ),
            B::WriteTexture(F::Rgb10a2Unorm) => (
                "#ifdef __spirv__\n[[vk::image_format(\"rgb10a2\")]]\n#endif\nRWTexture2D<float4>",
                "u",
                "texture2d<float,access::write>",
                "texture",
            ),
            B::WriteTexture(F::Rgba16Float) => (
                "#ifdef __spirv__\n[[vk::image_format(\"rgba16f\")]]\n#endif\nRWTexture2D<float4>",
                "u",
                "texture2d<half,access::write>",
                "texture",
            ),
            B::WriteTexture(_) | B::ReadWriteTexture(_) => (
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
    dx.push_str(match launch {
        Launch::Compute(_) => concat!(
            "[numthreads(8,8,1)] void restir_step(",
            "uint2 p:SV_DispatchThreadID,uint lane:SV_GroupIndex){\n",
        ),
        // One invocation owns a full pixel path, independent of wave order.
        Launch::RayGeneration => {
            "[shader(\"raygeneration\")] void restir_step(){\nuint2 p=DispatchRaysIndex().xy;\n"
        }
    });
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
