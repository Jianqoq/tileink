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
struct NativeSource {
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
#[allow(
    dead_code,
    reason = "Shared compiler helpers expose different entry points in standalone tests and backend builds."
)]
#[path = "../src/native/runtime/program_shader/dxc.rs"]
mod runtime_dxc;

#[test]
fn ray_query_flags_follow_the_declared_shader_interface() -> Result<()> {
    let mut source = NativeSource {
        entry: "trace".into(),
        workgroup: [8, 8, 1],
        hlsl: None,
        interface_bindings: std::rc::Rc::from([]),
    };
    let extension = "-fspv-extension=SPV_KHR_ray_query";
    let plain = runtime_dxc::flags(&source, "spirv")?;
    assert!(!plain.iter().any(|s| s == extension));
    source.interface_bindings = std::rc::Rc::from([tileink::ShaderBinding {
        slot: 0,
        name: "geometry".into(),
        kind: ShaderBindingKind::Acceleration,
    }]);
    for target in ["spirv", "dxil"] {
        let flags = runtime_dxc::flags(&source, target)?;
        assert!(flags.iter().any(|s| s == "cs_6_5"));
        assert_eq!(flags.iter().any(|s| s == extension), target == "spirv");
        assert!(flags.iter().any(|s| s == "-Gis"));
    }
    Ok(())
}

#[test]
fn missing_hlsl_source_is_reported_before_toolchain_discovery() {
    let source = NativeSource {
        entry: "paint".into(),
        interface_bindings: std::rc::Rc::from([]),
        workgroup: [256, 1, 1],
        hlsl: None,
    };
    match runtime_dxc::compile(&source, "dxil") {
        Err(error) => assert_eq!(error.to_string(), "shader has no HLSL source"),
        Ok(_) => panic!("missing source compiled"),
    }
}
#[test]
fn dynamic_user_interface_preserves_names_slots_precision_and_workgroup() {
    use tileink::{ShaderBinding as B, ShaderBindingKind as K, ShaderTextureFormat as F};
    let source = NativeSource {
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
