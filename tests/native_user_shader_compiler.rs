//! Compile the shared runtime DXC path on every host, including Metal-only CI.
#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        reason = "Test setup and assertions abort on failure; production builds are checked separately"
    )
)]
#[allow(
    dead_code,
    reason = "Each standalone test loads only one cache consumer."
)]
#[path = "../src/native/runtime/cache_directory.rs"]
mod cache_directory;
#[allow(
    dead_code,
    reason = "Standalone compiler tests use only part of the shared build helpers"
)]
#[path = "../build/gpu_constants.rs"]
mod gpu_constants;
#[allow(
    dead_code,
    reason = "Shared compiler helpers expose different entry points in standalone tests and backend builds."
)]
#[path = "../build/hex.rs"]
mod hex;
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
use tileink::{ShaderBindingKind, ShaderTextureFormat};
#[allow(
    dead_code,
    reason = "Shared compiler helpers expose different entry points in standalone tests and backend builds."
)] // The standalone DXC test crate omits the driver cache-hit consumer.
#[path = "../build/native/cache.rs"]
mod cache;
#[path = "../src/native/runtime/program_shader/execution.rs"]
mod execution;
use execution::KernelExecution;

struct NativeSource {
    execution: KernelExecution,
    entry: std::rc::Rc<str>,
    interface_bindings: std::rc::Rc<[tileink::ShaderBinding]>,
    workgroup: [u32; 3],
    hlsl: Option<String>,
}
impl NativeSource {
    fn text(&self, _metal: bool) -> Result<&str> {
        self.hlsl
            .as_deref()
            .ok_or_else(|| "shader has no HLSL source".into())
    }
}
#[path = "../src/native/runtime/program_shader/jobs.rs"]
mod jobs;
#[allow(
    dead_code,
    reason = "Shared compiler helpers expose different entry points in standalone tests and backend builds."
)]
#[path = "../src/native/runtime/program_shader/dxc.rs"]
mod runtime_dxc;

fn compile(source: &NativeSource, target: &str) -> Result<runtime_dxc::Compiled> {
    runtime_dxc::compile_batch(&[source], target)?
        .pop()
        .ok_or_else(|| "missing single artifact".into())
}

#[test]
fn empty_batch_needs_no_toolchain() -> Result<()> {
    assert!(runtime_dxc::compile_batch(&[], "dxil")?.is_empty());
    Ok(())
}

#[test]
fn compute_flags_keep_precise_math_without_ray_extensions() -> Result<()> {
    let source = NativeSource {
        execution: KernelExecution::Compute,
        entry: "shade".into(),
        workgroup: [8, 8, 1],
        hlsl: None,
        interface_bindings: std::rc::Rc::from([]),
    };
    for target in ["spirv", "dxil"] {
        let flags = runtime_dxc::flags(&source, target)?;
        assert!(flags.iter().any(|s| s == "-Gis"));
        assert!(!flags.iter().any(|s| s.contains("SPV_KHR_ray_query")));
    }
    Ok(())
}

#[test]
fn missing_hlsl_source_is_reported_before_toolchain_discovery() {
    let source = NativeSource {
        execution: KernelExecution::Compute,
        entry: "paint".into(),
        interface_bindings: std::rc::Rc::from([]),
        workgroup: [256, 1, 1],
        hlsl: None,
    };
    match compile(&source, "dxil") {
        Err(error) => assert_eq!(error.to_string(), "shader has no HLSL source"),
        Ok(_) => panic!("missing source compiled"),
    }
}
#[test]
fn dynamic_user_interface_preserves_names_slots_precision_and_workgroup() {
    use tileink::{ShaderBinding as B, ShaderBindingKind as K, ShaderTextureFormat as F};
    let source = NativeSource {
        execution: KernelExecution::Compute,
        entry: "custom".into(),
        workgroup: [16, 8, 1],
        hlsl: None,
        interface_bindings: std::rc::Rc::from([
            B {
                name: "params".into(),
                slot: 7,
                kind: K::Uniform(32),
            },
            B {
                name: "atlas".into(),
                slot: 12,
                kind: K::TextureArray,
            },
            B {
                name: "images".into(),
                slot: 30,
                kind: K::TextureTable(2),
            },
            B {
                name: "config".into(),
                slot: 0,
                kind: K::Config,
            },
            B {
                name: "hdr".into(),
                slot: 2,
                kind: K::ReadWriteTexture(F::Rgba32Float),
            },
            B {
                name: "buffer".into(),
                slot: 4,
                kind: K::ReadWriteBuffer,
            },
            B {
                name: "s".into(),
                slot: 6,
                kind: K::Sampler,
            },
        ]),
    };
    let interface = runtime_dxc::interface(&source);
    assert_eq!(interface.workgroup, [16, 8, 1]);
    assert_eq!(interface.resources["params"].size, 32);
    assert!(interface.resources["params"].fields.is_empty());
    assert_eq!(interface.resources["atlas"].binding, 12);
    assert_eq!(interface.resources["images"].count, 2);
    assert_eq!(interface.resources["hdr"].size, 16);
    assert_eq!(interface.resources["buffer"].binding, 4);
    assert_eq!(interface.resources["s"].size, 0);
    assert_eq!(interface.resources["config"].fields.len(), 28);
}

#[path = "native_user_shader_compiler/process.rs"]
mod process;

// The Vulkan instance writer uses pairs for the 104-byte PTLAS records
// and four words for the aligned object table. Validate the actual DXC
// layouts, and reject padded triples and reinterpretation as floats.
#[cfg(all(feature = "vulkan", target_os = "windows"))]
#[test]
fn spirv_storage_rows_require_tightly_packed_uint_vectors() -> Result<()> {
    for (ty, allowed) in [
        ("uint2", true),
        ("uint4", true),
        ("uint3", false),
        ("float4", false),
    ] {
        let source = NativeSource {
            execution: KernelExecution::Compute,
            entry: "write_row".into(),
            interface_bindings: std::rc::Rc::from([tileink::ShaderBinding {
                name: "rows".into(),
                slot: 0,
                kind: ShaderBindingKind::ReadWriteBuffer,
            }]),
            workgroup: [8, 8, 1],
            hlsl: Some(format!(
                "RWStructuredBuffer<{ty}> rows : register(u0);
                [numthreads(8,8,1)] void write_row(uint i : SV_GroupIndex) {{ rows[i]=({ty})i; }}"
            )),
        };
        let result = compile(&source, "spirv");
        if allowed {
            result?;
        } else {
            let Err(error) = result else {
                panic!("accepted {ty}")
            };
            assert!(
                error.to_string().contains("SPIR-V byte buffer uint array"),
                "{ty} {error}"
            );
        }
    }
    Ok(())
}
