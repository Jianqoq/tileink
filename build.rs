#[cfg(any(feature = "dx12", feature = "vulkan", feature = "metal"))]
#[path = "build/hex.rs"]
mod hex;
#[cfg(any(feature = "dx12", feature = "vulkan", feature = "metal"))]
#[path = "build/native.rs"]
mod native_shaders;

#[path = "build/gpu_constants.rs"]
mod gpu_constants;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo:rustc-check-cfg=cfg(tileink_native_runtime)");
    let platform = std::env::var("CARGO_CFG_TARGET_OS")?;
    // The standalone DX12 hosts publish their SDK selection before D3D12
    // loads. Never change linker options in a downstream application's EXE.
    if cfg!(feature = "dx12")
        && platform == "windows"
        && std::env::var("CARGO_CFG_TARGET_ENV")? == "msvc"
        && std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/support/graphics/agility.rs")
            .is_file()
    {
        for group in ["examples", "tests"] {
            // Cargo applies these flags to the group. CPU-only binaries
            // have no D3D12 imports, so LINK discards the unused delay load.
            println!("cargo:rustc-link-arg-{group}=/IGNORE:4199");
            println!("cargo:rustc-link-arg-{group}=delayimp.lib");
            println!("cargo:rustc-link-arg-{group}=/DELAYLOAD:d3d12.dll");
        }
    }
    if (platform == "windows" && cfg!(any(feature = "dx12", feature = "vulkan")))
        || (platform == "macos" && cfg!(feature = "metal"))
    {
        println!("cargo:rustc-cfg=tileink_native_runtime");
    }
    println!("cargo:rerun-if-changed=build/gpu_constants.rs");
    println!("cargo:rerun-if-changed=build/hlsl_source.rs");
    println!("cargo:rerun-if-changed=src/shaders/hlsl/constants.hlsli");
    gpu_constants::write_rust(&std::path::PathBuf::from(
        std::env::var_os("OUT_DIR").ok_or("missing OUT_DIR")?,
    ))?;
    #[cfg(any(feature = "dx12", feature = "vulkan", feature = "metal"))]
    native_shaders::generate()?;
    println!("cargo:rerun-if-changed=build.rs");
    Ok(())
}

#[path = "src/backend_features.rs"]
mod backend_features;
