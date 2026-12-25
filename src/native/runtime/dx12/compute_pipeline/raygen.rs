//! One DXR shader record per cached pipeline. The integrator uses inline
//! queries, so it never dispatches a hit, miss or callable shader.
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
        let config = D3D12_RAYTRACING_SHADER_CONFIG {
            MaxPayloadSizeInBytes: 0,
            MaxAttributeSizeInBytes: 8,
        };
        // DXR 1.2 ALLOW_OPACITY_MICROMAPS is not yet in windows 0.62.
        // This is the RT pipeline flag. Compute PSOs use a different bit.
        const ALLOW_OPACITY_MICROMAPS: i32 = 0x400;
        let pipeline = D3D12_RAYTRACING_PIPELINE_CONFIG1 {
            MaxTraceRecursionDepth: 1,
            Flags: D3D12_RAYTRACING_PIPELINE_FLAGS(if omm { ALLOW_OPACITY_MICROMAPS } else { 0 }),
        };
        let parts = [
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
        ];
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
        let table = buffer::create(
            device,
            D3D12_RAYTRACING_SHADER_TABLE_BYTE_ALIGNMENT as usize,
            D3D12_HEAP_TYPE_UPLOAD,
            D3D12_RESOURCE_STATE_GENERIC_READ,
            D3D12_RESOURCE_FLAG_NONE,
            Some(record),
        )?;
        Ok(Self { state, table })
    }

    pub(in crate::native::runtime::dx12) fn launch(
        &self,
        list: &ID3D12GraphicsCommandList,
        grid: [u32; 3],
    ) -> Result<()> {
        let [width, height] = dimensions(grid).ok_or("invalid DXR ray-generation grid")?;
        let dxr: ID3D12GraphicsCommandList4 = list.cast()?;
        // SAFETY: The global root signature and descriptor tables are already
        // bound. The committed buffer is aligned for a single shader record.
        unsafe {
            dxr.SetPipelineState1(&self.state);
            dxr.DispatchRays(&D3D12_DISPATCH_RAYS_DESC {
                RayGenerationShaderRecord: D3D12_GPU_VIRTUAL_ADDRESS_RANGE {
                    StartAddress: self.table.GetGPUVirtualAddress(),
                    SizeInBytes: u64::from(D3D12_SHADER_IDENTIFIER_SIZE_IN_BYTES),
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
