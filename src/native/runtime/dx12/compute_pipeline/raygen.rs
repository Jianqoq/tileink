//! DXR shader tables for inline queries and optional committed triangle hits.
use super::super::{Dx12, Result, buffer};
use crate::native::shaders::ShaderArtifact;
use std::mem::ManuallyDrop;
use windows::{
    Win32::Graphics::Direct3D12::*,
    core::{HSTRING, Interface},
};

fn supported([w, h]: [u32; 2]) -> bool {
    w != 0
        && h != 0
        && u64::from(w) * u64::from(h)
            <= u64::from(D3D12_RAYTRACING_MAX_RAY_GENERATION_SHADER_THREADS)
}

fn dimensions([x, y, z]: [u32; 3]) -> Option<[u32; 2]> {
    let size = [x.checked_mul(8)?, y.checked_mul(8)?];
    (z == 1 && supported(size)).then_some(size)
}

impl Dx12 {
    pub(in crate::native::runtime) const fn reorders_threads(&self) -> bool {
        self.gpu.ray_tier >= 12 && self.gpu.reorders_threads
    }

    pub(in crate::native::runtime) fn supports_local_ray_generation(&self, size: [u32; 2]) -> bool {
        self.ray_queries() && supported(size)
    }
}

#[derive(Clone)]
pub(in crate::native::runtime::dx12) struct Kernel {
    state: ID3D12StateObject,
    table: ID3D12Resource,
    invoke: bool,
}

impl Kernel {
    pub(super) fn new(
        device: &ID3D12Device,
        signature: &ID3D12RootSignature,
        shader: &ShaderArtifact<'_>,
        omm: bool,
    ) -> Result<Self> {
        let dxr: ID3D12Device5 = device.cast()?;
        let library = D3D12_DXIL_LIBRARY_DESC {
            DXILLibrary: D3D12_SHADER_BYTECODE {
                pShaderBytecode: shader.bytes.as_ptr().cast(),
                BytecodeLength: shader.bytes.len(),
            },
            ..Default::default()
        };
        let mut root = D3D12_GLOBAL_ROOT_SIGNATURE {
            pGlobalRootSignature: ManuallyDrop::new(Some(signature.clone())),
        };
        let invoke = shader.entry == "sampling_hit";
        let config = D3D12_RAYTRACING_SHADER_CONFIG {
            MaxPayloadSizeInBytes: if invoke { 80 } else { 0 },
            MaxAttributeSizeInBytes: 8,
        };
        // DXR 1.2 ALLOW_OPACITY_MICROMAPS is not yet in windows 0.62.
        // This is the RT pipeline flag. Compute PSOs use a different bit.
        const ALLOW_OPACITY_MICROMAPS: i32 = 0x400;
        let pipeline = D3D12_RAYTRACING_PIPELINE_CONFIG1 {
            MaxTraceRecursionDepth: 1,
            Flags: D3D12_RAYTRACING_PIPELINE_FLAGS(if omm { ALLOW_OPACITY_MICROMAPS } else { 0 }),
        };
        // The RT pipeline flag above applies to TraceRay. Inline RayQuery
        // before SM 6.9 uses a separate state-object opt-in (Agility 1.620).
        // Microsoft DirectX-Headers v1.620.1, D3D12_STATE_OBJECT_FLAGS.
        const RAYQUERY_ALLOW_OPACITY_MICROMAPS_ON_PRE_SM69_SHADERS: i32 = 0x800;
        let ray_query = D3D12_STATE_OBJECT_CONFIG {
            Flags: D3D12_STATE_OBJECT_FLAGS(RAYQUERY_ALLOW_OPACITY_MICROMAPS_ON_PRE_SM69_SHADERS),
        };
        let group_name = HSTRING::from("TiSurfaceGroup");
        let closest_name = HSTRING::from("ti_closest_vertex");
        let group = D3D12_HIT_GROUP_DESC {
            HitGroupExport: windows::core::PCWSTR(group_name.as_ptr()),
            Type: D3D12_HIT_GROUP_TYPE_TRIANGLES,
            ClosestHitShaderImport: windows::core::PCWSTR(closest_name.as_ptr()),
            ..Default::default()
        };
        let parts = [
            D3D12_STATE_SUBOBJECT {
                Type: D3D12_STATE_SUBOBJECT_TYPE_HIT_GROUP,
                pDesc: (&raw const group).cast(),
            },
            D3D12_STATE_SUBOBJECT {
                Type: D3D12_STATE_SUBOBJECT_TYPE_DXIL_LIBRARY,
                pDesc: (&raw const library).cast(),
            },
            D3D12_STATE_SUBOBJECT {
                Type: D3D12_STATE_SUBOBJECT_TYPE_GLOBAL_ROOT_SIGNATURE,
                pDesc: (&raw const root).cast(),
            },
            D3D12_STATE_SUBOBJECT {
                Type: D3D12_STATE_SUBOBJECT_TYPE_RAYTRACING_SHADER_CONFIG,
                pDesc: (&raw const config).cast(),
            },
            D3D12_STATE_SUBOBJECT {
                Type: D3D12_STATE_SUBOBJECT_TYPE_RAYTRACING_PIPELINE_CONFIG1,
                pDesc: (&raw const pipeline).cast(),
            },
            D3D12_STATE_SUBOBJECT {
                Type: D3D12_STATE_SUBOBJECT_TYPE_STATE_OBJECT_CONFIG,
                pDesc: (&raw const ray_query).cast(),
            },
        ];
        let inline_omm = omm;
        let parts = &parts[usize::from(!invoke)..parts.len() - usize::from(!inline_omm)];
        let desc = D3D12_STATE_OBJECT_DESC {
            Type: D3D12_STATE_OBJECT_TYPE_RAYTRACING_PIPELINE,
            NumSubobjects: parts.len() as u32,
            pSubobjects: parts.as_ptr(),
        };
        // SAFETY: Every subobject and its backing data live through synchronous
        // state creation. Release the root clone on both success and failure.
        let state = unsafe {
            let result = dxr.CreateStateObject::<ID3D12StateObject>(&raw const desc);
            ManuallyDrop::drop(&mut root.pGlobalRootSignature);
            result?
        };
        let properties: ID3D12StateObjectProperties = state.cast()?;
        // SAFETY: The state owns the fixed-size identifier. Copy it immediately
        // into a table kept alive by the cached kernel and all in-flight frames.
        let record = unsafe {
            let code = properties.GetShaderIdentifier(&HSTRING::from(shader.entry));
            if code.is_null() {
                return Err("missing DXR ray-generation shader identifier".into());
            }
            std::slice::from_raw_parts(
                code.cast::<u8>(),
                D3D12_SHADER_IDENTIFIER_SIZE_IN_BYTES as usize,
            )
        };
        let mut records = [0u8; 96];
        records[..record.len()].copy_from_slice(record);
        if invoke {
            // SAFETY: Copy the single triangle group's handle during state ownership.
            let hit = unsafe { properties.GetShaderIdentifier(&group_name) };
            if hit.is_null() {
                return Err("missing closest-hit identifier".into());
            }
            // SAFETY: GetShaderIdentifier returned a non-null identifier of
            // the API-defined size. The state object remains live during this copy.
            let identifier = unsafe {
                std::slice::from_raw_parts(
                    hit.cast::<u8>(),
                    D3D12_SHADER_IDENTIFIER_SIZE_IN_BYTES as usize,
                )
            };
            records[64..].copy_from_slice(identifier);
        }
        let table = buffer::create(
            device,
            if invoke { 96 } else { 64 },
            D3D12_HEAP_TYPE_UPLOAD,
            D3D12_RESOURCE_STATE_GENERIC_READ,
            D3D12_RESOURCE_FLAG_NONE,
            Some(if invoke { &records } else { record }),
        )?;
        Ok(Self {
            state,
            table,
            invoke,
        })
    }

    pub(in crate::native::runtime::dx12) fn launch(
        &self,
        list: &ID3D12GraphicsCommandList,
        grid: [u32; 3],
    ) -> Result<()> {
        let [width, height] = dimensions(grid).ok_or("invalid DXR ray-generation grid")?;
        let dxr: ID3D12GraphicsCommandList4 = list.cast()?;
        // SAFETY: The global root signature and descriptor tables are already
        // bound. The optional hit table starts at a separate 64-byte boundary.
        unsafe {
            dxr.SetPipelineState1(&self.state);
            dxr.DispatchRays(&D3D12_DISPATCH_RAYS_DESC {
                RayGenerationShaderRecord: D3D12_GPU_VIRTUAL_ADDRESS_RANGE {
                    StartAddress: self.table.GetGPUVirtualAddress(),
                    SizeInBytes: u64::from(D3D12_SHADER_IDENTIFIER_SIZE_IN_BYTES),
                },
                HitGroupTable: if self.invoke {
                    D3D12_GPU_VIRTUAL_ADDRESS_RANGE_AND_STRIDE {
                        StartAddress: self.table.GetGPUVirtualAddress() + 64,
                        SizeInBytes: 32,
                        StrideInBytes: 32,
                    }
                } else {
                    D3D12_GPU_VIRTUAL_ADDRESS_RANGE_AND_STRIDE::default()
                },
                Width: width,
                Height: height,
                Depth: 1,
                ..Default::default()
            });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ray_generation_checks_padded_dxr_limits() {
        assert_eq!(dimensions([240, 135, 1]), Some([1920, 1080]));
        assert_eq!(dimensions([4096, 4096, 1]), Some([32768, 32768]));
        for grid in [
            [0, 135, 1],
            [240, 0, 1],
            [1, 1, 2],
            [4097, 4096, 1],
            [u32::MAX, 1, 1],
        ] {
            assert_eq!(dimensions(grid), None);
        }
    }
}
