use super::*;
use std::mem::ManuallyDrop;
use windows::core::PCSTR;

use crate::native::runtime::graphics::Program;
fn root_signature(device: &ID3D12Device, program: Program) -> Result<ID3D12RootSignature> {
    let range = D3D12_DESCRIPTOR_RANGE {
        RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_SRV,
        NumDescriptors: program.slots(),
        ..Default::default()
    };
    let parameters = [
        D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
            Anonymous: D3D12_ROOT_PARAMETER_0 {
                DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE {
                    NumDescriptorRanges: 1,
                    pDescriptorRanges: &raw const range,
                },
            },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        },
        D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_CBV,
            Anonymous: D3D12_ROOT_PARAMETER_0 {
                Descriptor: D3D12_ROOT_DESCRIPTOR::default(),
            },
            ShaderVisibility: if matches!(
                program,
                Program::Cutout | Program::CutoutExtended | Program::CutoutSequential
            ) {
                D3D12_SHADER_VISIBILITY_ALL
            } else {
                D3D12_SHADER_VISIBILITY_VERTEX
            },
        },
        D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
            Anonymous: D3D12_ROOT_PARAMETER_0 {
                Constants: D3D12_ROOT_CONSTANTS {
                    ShaderRegister: 1,
                    Num32BitValues: 1,
                    ..Default::default()
                },
            },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_VERTEX,
        },
    ];
    let desc = D3D12_ROOT_SIGNATURE_DESC {
        NumParameters: 3,
        pParameters: parameters.as_ptr(),
        Flags: D3D12_ROOT_SIGNATURE_FLAG_ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT,
        ..Default::default()
    };
    let mut blob = None;
    // SAFETY: The parameter/range arrays live through serialization. The serialized
    // blob retains the bytes until CreateRootSignature copies them.
    unsafe {
        D3D12SerializeRootSignature(
            &raw const desc,
            D3D_ROOT_SIGNATURE_VERSION_1,
            &raw mut blob,
            None,
        )?;
        let blob = blob.ok_or("no DX12 graphics root signature")?;
        let bytes =
            std::slice::from_raw_parts(blob.GetBufferPointer().cast(), blob.GetBufferSize());
        Ok(device.CreateRootSignature(0, bytes)?)
    }
}

pub(super) fn create(
    device: &ID3D12Device,
    key: crate::native::runtime::graphics::SurfaceKey,
    identity: &[u8],
    messages: &super::super::validation::Validation,
    format: DXGI_FORMAT,
) -> Result<(ID3D12RootSignature, ID3D12PipelineState)> {
    let (vs, ps, hash) = key.stages();
    let (program, blend, samples) = (key.program, key.blend, key.samples);
    let pbr = program.is_surface();
    let root = root_signature(device, program)?;
    let attribute = |name: &'static std::ffi::CStr, offset, format| D3D12_INPUT_ELEMENT_DESC {
        SemanticName: PCSTR(name.as_ptr().cast()),
        Format: format,
        AlignedByteOffset: offset,
        ..Default::default()
    };
    let vertex = [
        attribute(c"POSITION", 0, DXGI_FORMAT_R32G32B32_FLOAT),
        attribute(c"NORMAL", 12, DXGI_FORMAT_R32G32B32_FLOAT),
        attribute(c"TEXCOORD", 24, DXGI_FORMAT_R32G32_FLOAT),
        attribute(c"TANGENT", 32, DXGI_FORMAT_R32G32B32A32_FLOAT),
        attribute(c"COLOR", 48, DXGI_FORMAT_R32G32B32A32_FLOAT),
        attribute(c"UVONE", 64, DXGI_FORMAT_R32G32_FLOAT),
        attribute(c"UVPAIR", 72, DXGI_FORMAT_R32G32B32A32_FLOAT),
    ];
    let attributes = &vertex[..if pbr || program == Program::CutoutExtended {
        7
    } else {
        3
    }];
    let shader = |bytes: &[u8]| D3D12_SHADER_BYTECODE {
        pShaderBytecode: bytes.as_ptr().cast(),
        BytecodeLength: bytes.len(),
    };
    let mut desc = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
        VS: shader(vs),
        PS: shader(ps),
        InputLayout: D3D12_INPUT_LAYOUT_DESC {
            pInputElementDescs: attributes.as_ptr(),
            NumElements: attributes.len() as u32,
        },
        PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
        RasterizerState: D3D12_RASTERIZER_DESC {
            FillMode: D3D12_FILL_MODE_SOLID,
            CullMode: D3D12_CULL_MODE_NONE,
            FrontCounterClockwise: true.into(),
            DepthClipEnable: true.into(),
            ..Default::default()
        },
        DepthStencilState: D3D12_DEPTH_STENCIL_DESC {
            DepthEnable: true.into(),
            DepthWriteMask: D3D12_DEPTH_WRITE_MASK_ALL,
            DepthFunc: D3D12_COMPARISON_FUNC_LESS,
            ..Default::default()
        },
        SampleMask: u32::MAX,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: samples,
            Quality: 0,
        },
        NumRenderTargets: 1,
        DSVFormat: DXGI_FORMAT_D32_FLOAT,
        ..Default::default()
    };
    desc.RTVFormats[0] = format;
    desc.BlendState.RenderTarget[0] = D3D12_RENDER_TARGET_BLEND_DESC {
        BlendEnable: blend.into(),
        SrcBlend: D3D12_BLEND_ONE,
        DestBlend: D3D12_BLEND_INV_SRC_ALPHA,
        BlendOp: D3D12_BLEND_OP_ADD,
        SrcBlendAlpha: D3D12_BLEND_ONE,
        DestBlendAlpha: D3D12_BLEND_INV_SRC_ALPHA,
        BlendOpAlpha: D3D12_BLEND_OP_ADD,
        RenderTargetWriteMask: D3D12_COLOR_WRITE_ENABLE_ALL.0 as u8,
        ..Default::default()
    };
    // SAFETY: Native bytecode and vertex attributes live through creation.
    // Release the explicit COM clone exactly once on either return path.
    unsafe {
        let result = super::super::compute_pipeline::cached(
            identity,
            messages,
            &hash,
            b"native-forward-v1",
            |data| {
                let mut attempt = desc.clone();
                attempt.pRootSignature = ManuallyDrop::new(Some(root.clone()));
                if !data.is_empty() {
                    attempt.CachedPSO = D3D12_CACHED_PIPELINE_STATE {
                        pCachedBlob: data.as_ptr().cast(),
                        CachedBlobSizeInBytes: data.len(),
                    };
                }
                let state = device.CreateGraphicsPipelineState(&raw const attempt);
                ManuallyDrop::drop(&mut attempt.pRootSignature);
                state
            },
        );

        Ok((root, result?))
    }
}
