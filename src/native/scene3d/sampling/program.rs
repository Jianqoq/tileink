//! A single binding list generates native declarations and the reflection
//! contract. Unused features do not introduce dummy textures.
use super::super::invalid;
use super::gpu;
use crate::{
    NativeError, ShaderBindingKind as B, ShaderPipeline, ShaderResourceKind as R, ShaderSources,
    ShaderTextureFormat as F,
};
use std::fmt::Write;

const FORMAT: F = F::Rgba32Float;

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
        super::scene::Layout::default(),
    )
}
pub(in crate::native::scene3d) fn indexed_kernel(
    size: [u32; 2],
    inputs: &[&'static str],
    prelude: &str,
    groups: &str,
    body: &str,
    descriptors: super::scene::Layout,
) -> Result<ShaderPipeline, NativeError> {
    configured_kernel(size, inputs, prelude, groups, body, descriptors, 96)
}

pub(super) enum Launch<'a> {
    Compute(&'a str),
    /// The update is complete in its storage buffers and needs no image slot.
    BufferUpdate,
    /// A ray-generation entry which only updates its explicit buffers.
    RayBufferUpdate,
    RayGeneration,
    HitGeneration,
}
impl<'a> From<&'a str> for Launch<'a> {
    fn from(value: &'a str) -> Self {
        Self::Compute(value)
    }
}

// Declare the rotation and sky table layout together. Other sky
// consumers (e.g. the NEE-AT table build) don't sample directions.
pub(super) fn lighting_kernel<'a>(
    size: [u32; 2],
    inputs: &[&'static str],
    prelude: &str,
    launch: impl Into<Launch<'a>>,
    body: &str,
    descriptors: super::scene::Layout,
) -> Result<ShaderPipeline, NativeError> {
    let prelude = format!("#define TI_HAS_SKY_ROTATION 1\n{prelude}");
    configured_kernel(size, inputs, &prelude, launch, body, descriptors, 128)
}

// Arrays occupy contiguous registers on DX12. Vulkan also requires
// unique binding numbers across resource types. Never reuse the geometry
// table at 30, the material buffer at 15, or an image array's t-registers.
fn free_registers(masks: u32, pages: u32) -> impl Iterator<Item = u32> {
    (1..15).chain(16 + (masks + pages).max(1)..30)
}
#[test]
fn lighting_bindings_skip_material_and_mesh_slots() {
    let slots = free_registers(1, 2).collect::<Vec<_>>();
    assert_eq!(&slots[13..17], &[14, 19, 20, 21]);
    assert!(
        slots
            .iter()
            .all(|&i| i < 30 && i != 15 && !(16..19).contains(&i))
    );

    // An array interior can hold a UAV, never a fifteenth scalar SRV.
    // Exhaustion must be reported before a binding aliases settings at 0.
    let layout = super::scene::Layout {
        meshes: 1,
        masks: 1,
        pages: 13,
        opacity: true,
        nee_exclusions: false,
        transport_masks: false,
        clustered: false,
        grouped: false,
        organized: false,
        software: false,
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
    descriptors: super::scene::Layout,
    settings_bytes: u32,
) -> Result<ShaderPipeline, NativeError> {
    let launch = launch.into();
    let groups = match launch {
        Launch::Compute(g) => g,
        Launch::BufferUpdate
        | Launch::RayBufferUpdate
        | Launch::RayGeneration
        | Launch::HitGeneration => "",
    };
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
    // D111a. A pooled rear probe can have more inputs than scalar
    // registers. Leave the normal ABI unchanged when they all fit.
    // Only UAVs may use an interior slot (never an array's base).
    let crowded = inputs
        .iter()
        .filter(|&&name| {
            !matches!(
                name,
                "opacity_maps" | "path_maps" | "path_table" | "mesh_buffers"
            )
        })
        .count()
        > free_registers(descriptors.masks, descriptors.pages).count();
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
            "next_queue" | "hy_front_queue" | "local_counts" | "path_state" | "frame_grid"
            | "nee_output" | "launch" | "photon_grid" | "guide_slots" => {
                (R::Buffer, B::ReadWriteBuffer)
            }
            "scene_as" => (R::Acceleration, B::Acceleration),
            "gi_records" => (R::Buffer, B::ReadWriteStructuredBuffer(32)),
            "path_table" | "raw_data" | "objects" | "worklist" | "nee_prior" | "cache_read"
            | "soft_data" | "soft_top" | "gi_options" => (R::Buffer, B::ReadBuffer),
            "film_signals"
            | "nrc_records"
            | "path_layers"
            | "hy_direct_rw"
            | "gi_positions"
            | "hy_rear_signal"
            | "hy_transmission_out" => (R::Texture(FORMAT), B::ReadWriteTexture(FORMAT)),
            "feedback_out" | "secondary_out" | "guide_out" | "moments_out" | "cost_out" => {
                (R::Texture(FORMAT), B::WriteTexture(FORMAT))
            }
            "hy_normal_out" => (
                R::Texture(F::Rgb10a2Unorm),
                B::WriteTexture(F::Rgb10a2Unorm),
            ),
            "hy_motion_out" | "hy_depth_out" | "hy_hdr_out" | "hy_signal_out" => {
                (R::Texture(F::Rgba16Float), B::WriteTexture(F::Rgba16Float))
            }
            "hy_upscaled" | "hy_filtered" | "virtual_motion" | "virtual_depth" => {
                (R::Texture(F::Rgba16Float), B::Texture)
            }
            "ti_mask" | "raster_ids" => (R::Texture(F::Rgba8Unorm), B::Texture),
            _ => (R::Texture(FORMAT), B::Texture),
        };
        slots.push((
            match name {
                "opacity_maps" => 16,
                "path_maps" => 16 + descriptors.masks,
                "path_table" => 15,
                "mesh_buffers" => 30,
                "path_state" | "local_counts" | "nrc_records" | "path_layers" if local => {
                    array_uavs
                        .next()
                        .or_else(|| free.next())
                        .ok_or_else(exhausted)?
                }
                _ if crowded
                    && matches!(
                        binding,
                        B::ReadWriteBuffer
                            | B::ReadWriteStructuredBuffer(_)
                            | B::WriteTexture(_)
                            | B::ReadWriteTexture(_)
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
    if !matches!(launch, Launch::BufferUpdate | Launch::RayBufferUpdate) {
        let dst = free
            .next()
            .or_else(|| array_uavs.next())
            .ok_or_else(exhausted)?;
        slots.push((dst, "dst", B::WriteTexture(FORMAT)));
        kinds.push(R::Texture(FORMAT));
    }
    // Inline queries require globally declared resources before their helpers.
    let (header, functions) = prelude
        .split_once("// TI_SCENE_FUNCTIONS")
        .unwrap_or((prelude, ""));
    let mut dx = header.to_owned();
    if descriptors.clustered {
        dx.push_str("\n#define TI_CLUSTERED_BLAS 1\n");
    } else if descriptors.grouped {
        dx.push_str("\n#define TI_POSE_GROUPS 1\n");
    } else if descriptors.organized {
        dx.push_str("\n#define TI_ORGANIZED_BLAS 1\n");
    }
    dx.push('\n');
    let mut metal = format!(
        "#include <metal_stdlib>\nusing namespace metal;\n{prelude}\nkernel void sampling_step(\n"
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
            B::ReadWriteStructuredBuffer(_) if *name == "gi_records" => {
                ("RWStructuredBuffer<RTXDI_PackedGIReservoir>", "u", "", "")
            }
            B::ReadWriteStructuredBuffer(_) => {
                return Err(invalid("unexpected structured sampling resource"));
            }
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
    if descriptors.transport_masks {
        writeln!(
            dx,
            "#define TI_INTERIOR_MASK {}u\n#define TI_DIRECT_MASK {}u\n#define TI_CAMERA_MASK {}u\n#define TI_SECONDARY_MASK {}u",
            super::scene::INTERIOR_MASK,
            super::scene::DIRECT_MASK,
            super::scene::CAMERA_MASK,
            super::scene::SECONDARY_MASK
        )
        .map_err(|_| invalid("shader visibility mask"))?;
    }
    if descriptors.nee_exclusions {
        dx.push_str("#define TI_NEE_EXCLUSIONS 1\n");
    }
    if descriptors.software {
        dx.push_str(include_str!("../../../shaders/hybrid/mesh_access.hlsli"));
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
    let entry = if matches!(launch, Launch::HitGeneration) {
        "sampling_hit"
    } else {
        "sampling_step"
    };
    let signature = match launch {
        Launch::Compute(_) | Launch::BufferUpdate => concat!(
            "[numthreads(8,8,1)] void sampling_step(",
            "uint2 p:SV_DispatchThreadID,uint lane:SV_GroupIndex){\n",
        ),
        // One invocation owns a full pixel path, independent of wave order.
        Launch::RayBufferUpdate | Launch::RayGeneration | Launch::HitGeneration => {
            // SV_GroupIndex for the logical 8x8 block, independent of wave order.
            writeln!(dx, "[shader(\"raygeneration\")] void {entry}(){{")
                .map_err(|_| invalid("ray generation entry"))?;
            concat!(
                "uint2 p=DispatchRaysIndex().xy;\n",
                "uint lane=(p.x&7u)+8u*(p.y&7u);\n",
            )
        }
    };
    dx.push_str(signature);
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
        entry,
        size,
        &kinds,
        slots,
    )
    .map_err(|e| invalid(&e.to_string()))
}
