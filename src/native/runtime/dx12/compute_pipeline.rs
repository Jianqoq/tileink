use super::super::program_shader::KernelExecution;
use super::{
    Result,
    validation::{Validation, cache_retryable},
};
use crate::native::shaders::{BindingKind, ShaderArtifact};
#[path = "compute_pipeline/raygen.rs"]
mod raygen;
use std::{collections::BTreeMap, mem::ManuallyDrop};
use windows::{
    Win32::Graphics::{Direct3D12::*, Dxgi::*},
    core::Interface,
};
#[derive(Clone)]
pub(super) enum Program {
    Compute(ID3D12PipelineState),
    RayGeneration(raygen::Kernel),
}
#[derive(Clone)]
pub struct Pipeline {
    pub signature: ID3D12RootSignature,
    pub(super) program: Program,
    pub resources: Option<u32>,
    pub samplers: Option<u32>,
    pub grid: Option<u32>,
}
pub fn identity(adapter: &IDXGIAdapter1, luid: &str, sdk: u32) -> Result<Vec<u8>> {
    // SAFETY: The retained adapter is live and all descriptor/driver output storage remains valid during these queries.
    unsafe {
        let d = adapter.GetDesc1()?;
        let driver = adapter.CheckInterfaceSupport(&IDXGIDevice::IID)?;
        Ok(serde_json::to_vec(
            &serde_json::json!({"api":"dx12","sdk":sdk,"vendor":d.VendorId,"device":d.DeviceId,"revision":d.Revision,"subsystem":d.SubSysId,"luid":luid,"driver":driver}),
        )?)
    }
}
pub fn prepare(
    device: &ID3D12Device,
    identity: &[u8],
    messages: &Validation,
    pipelines: &mut BTreeMap<String, Pipeline>,
    batch: &super::super::compute::ComputeBatch,
) -> Result<()> {
    let pending = batch.prepare_pipelines(pipelines, "dxil", |_| None)?;
    // The debug layer attributes cache rejection by message range. Do not
    // interleave those ranges. Normal creation only shares the D3D12 device.
    super::super::compute::Prepared::install(&pending, pipelines, messages.queue.is_none(), |job| {
        create(
            device,
            identity,
            messages,
            &job.artifact(),
            job.omm,
            job.execution,
        )
    })
}
fn create(
    device: &ID3D12Device,
    identity: &[u8],
    messages: &Validation,
    shader: &ShaderArtifact<'_>,
    omm: bool,
    execution: KernelExecution,
) -> Result<Pipeline> {
    // SAFETY: Validated reflection bounds descriptor ranges and root slots; shader and descriptor arrays remain live until synchronous pipeline creation returns.
    unsafe {
        let table = |sampler: bool| -> Result<Vec<D3D12_DESCRIPTOR_RANGE>> {
            let mut ranges = Vec::new();
            let mut offset = 0u32;
            for b in shader
                .bindings
                .iter()
                .filter(|b| !b.internal && (b.kind == BindingKind::Sampler) == sampler)
            {
                ranges.push(D3D12_DESCRIPTOR_RANGE {
                    RangeType: match b.kind {
                        BindingKind::Sampler => D3D12_DESCRIPTOR_RANGE_TYPE_SAMPLER,
                        BindingKind::Uniform => D3D12_DESCRIPTOR_RANGE_TYPE_CBV,
                        BindingKind::Read
                        | BindingKind::Acceleration
                        | BindingKind::Texture
                        | BindingKind::TextureArray
                        | BindingKind::TextureTable => D3D12_DESCRIPTOR_RANGE_TYPE_SRV,
                        BindingKind::Write
                        | BindingKind::TextureWrite
                        | BindingKind::TextureReadWrite => D3D12_DESCRIPTOR_RANGE_TYPE_UAV,
                    },
                    NumDescriptors: b.count,
                    BaseShaderRegister: b.slot,
                    RegisterSpace: 0,
                    OffsetInDescriptorsFromTableStart: offset,
                });
                offset = offset
                    .checked_add(b.count)
                    .ok_or("native root descriptor count overflow")?;
            }
            Ok(ranges)
        };
        let resource_ranges = table(false)?;
        let sampler_ranges = table(true)?;
        let mut parameters = Vec::new();
        let mut add_table = |ranges: &[D3D12_DESCRIPTOR_RANGE]| {
            if ranges.is_empty() {
                return None;
            }
            let index = parameters.len() as u32;
            parameters.push(D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE {
                        NumDescriptorRanges: ranges.len() as u32,
                        pDescriptorRanges: ranges.as_ptr(),
                    },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            });
            Some(index)
        };
        let resources = add_table(&resource_ranges);
        let samplers = add_table(&sampler_ranges);
        let grid = shader.bindings.iter().any(|b| b.internal).then(|| {
            let index = parameters.len() as u32;
            parameters.push(D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    Constants: D3D12_ROOT_CONSTANTS {
                        ShaderRegister: 31,
                        RegisterSpace: 0,
                        Num32BitValues: 4,
                    },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            });
            index
        });
        let desc = D3D12_ROOT_SIGNATURE_DESC {
            NumParameters: parameters.len() as u32,
            pParameters: parameters.as_ptr(),
            ..Default::default()
        };
        let mut serialized = None;
        let mut errors = None;
        D3D12SerializeRootSignature(
            &raw const desc,
            D3D_ROOT_SIGNATURE_VERSION_1,
            &raw mut serialized,
            Some(&raw mut errors),
        )?;
        let blob = serialized.ok_or("DX12 root-signature serialization returned no blob")?;
        let bytes =
            std::slice::from_raw_parts(blob.GetBufferPointer().cast(), blob.GetBufferSize());
        let signature: ID3D12RootSignature = device.CreateRootSignature(0, bytes)?;
        let build = |data: &[u8]| {
            let mut desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
                pRootSignature: ManuallyDrop::new(Some(signature.clone())),
                // DXR 1.2 RAYQUERY_ALLOW_OPACITY_MICROMAPS_ON_PRE_SM69_SHADERS.
                Flags: D3D12_PIPELINE_STATE_FLAGS(if omm { 0x80 } else { 0 }),
                CS: D3D12_SHADER_BYTECODE {
                    pShaderBytecode: shader.bytes.as_ptr().cast(),
                    BytecodeLength: shader.bytes.len(),
                },
                CachedPSO: D3D12_CACHED_PIPELINE_STATE {
                    pCachedBlob: if data.is_empty() {
                        std::ptr::null()
                    } else {
                        data.as_ptr().cast()
                    },
                    CachedBlobSizeInBytes: data.len(),
                },
                ..Default::default()
            };
            let result = device.CreateComputePipelineState::<ID3D12PipelineState>(&raw const desc);
            ManuallyDrop::drop(&mut desc.pRootSignature);
            result
        };
        let layout: &[u8] = if omm && samplers.is_some() {
            b"native-compute-sampler-table-v1-omm"
        } else if omm {
            b"native-compute-buffer-table-v1-omm"
        } else if samplers.is_some() {
            b"native-compute-sampler-table-v1"
        } else {
            b"native-compute-buffer-table-v1"
        };
        let program = match execution {
            KernelExecution::Compute => {
                Program::Compute(cached(identity, messages, shader.cache_key, layout, build)?)
            }
            KernelExecution::RayGeneration | KernelExecution::ReorderableRayGeneration => {
                Program::RayGeneration(raygen::Kernel::new(device, &signature, shader, omm)?)
            }
            KernelExecution::ShaderObject => return Err("Vulkan shader object on DX12".into()),
        };
        Ok(Pipeline {
            signature,
            program,
            resources,
            samplers,
            grid,
        })
    }
}

/// Both pipeline kinds share driver identity, integrity checks, cache rejection
/// diagnostics and retry policy. Never classify a lost device as a cache miss.
pub(super) fn cached(
    identity: &[u8],
    messages: &Validation,
    shader_key: &str,
    layout: &[u8],
    build: impl Fn(&[u8]) -> windows::core::Result<ID3D12PipelineState>,
) -> Result<ID3D12PipelineState> {
    let pipeline = std::cell::RefCell::new(None);
    super::super::pipeline_cache::load_or_create_for_layout(
        identity,
        shader_key,
        layout,
        |bytes| {
            let start = messages.count();
            match build(bytes) {
                Ok(state) => {
                    *pipeline.borrow_mut() = Some(state);
                    Ok(true)
                }
                Err(e) if cache_retryable(e.code()) => {
                    messages
                        .record_cache_rejection(start)
                        .map_err(|e| std::io::Error::other(e.to_string()))?;
                    Ok(false)
                }
                Err(e) => Err(std::io::Error::other(e)),
            }
        },
        || {
            let state = build(&[]).map_err(std::io::Error::other)?;
            // SAFETY: The compiled state owns its blob through this copy.
            let bytes = unsafe {
                let blob = state.GetCachedBlob().map_err(std::io::Error::other)?;
                std::slice::from_raw_parts(blob.GetBufferPointer().cast(), blob.GetBufferSize())
                    .to_vec()
            };
            *pipeline.borrow_mut() = Some(state);
            Ok(bytes)
        },
    )?;

    pipeline
        .into_inner()
        .ok_or_else(|| "missing cached pipeline".into())
}
