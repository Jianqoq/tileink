//! Native shader build orchestration. Runtime loads embedded compiled artifacts;
//! built-in sources compile during builds. Application shaders compile at runtime.
#[path = "native/abi.rs"]
mod abi;
#[path = "native/cache.rs"]
mod cache;
#[path = "native/dxc.rs"]
mod dxc;
#[path = "native/dxil_reflection.rs"]
mod dxil_reflection;
#[path = "native/interfaces.rs"]
mod interfaces;
#[cfg(feature = "metal")]
#[path = "native/metal.rs"]
mod metal;
#[cfg(feature = "metal")]
#[path = "native/metal_catalog.rs"]
mod metal_catalog;
#[path = "native/program.rs"]
mod program;
#[path = "native/source.rs"]
mod source;
#[path = "native/spirv.rs"]
mod spirv;
#[path = "native/toolchain.rs"]
mod toolchain;

use cache::{CacheKey, ShaderCache};
use dxc::{Dxc, digest};
use std::fmt::Write as _;
use std::{
    env, fs, io,
    path::{Path, PathBuf},
};

#[allow(
    clippy::unnecessary_debug_formatting,
    reason = "Generated Rust requires quoted and escaped path literals for include_bytes"
)]
pub fn generate() -> io::Result<()> {
    println!(
        "cargo:rustc-env=TILEINK_BUILD_TARGET={}",
        env::var("TARGET").map_err(io::Error::other)?
    );
    let root = PathBuf::from(
        env::var_os("CARGO_MANIFEST_DIR")
            .ok_or_else(|| io::Error::other("missing CARGO_MANIFEST_DIR"))?,
    );
    let out =
        PathBuf::from(env::var_os("OUT_DIR").ok_or_else(|| io::Error::other("missing OUT_DIR"))?);
    for variable in [
        "TILEINK_NATIVE_DXC_PATH",
        "TILEINK_NATIVE_SHADER_CACHE_DIR",
        "CARGO_TARGET_DIR",
        "LOCALAPPDATA",
        "XDG_CACHE_HOME",
        "HOME",
    ] {
        println!("cargo:rerun-if-env-changed={variable}");
    }
    for file in [
        "build/native.rs",
        "build/native/abi.rs",
        "build/native/interfaces.rs",
        "build/native/interfaces/scan.rs",
        "build/native/interfaces/coarse.rs",
        "build/native/interfaces/validation.rs",
        "build/native/interfaces/fine.rs",
        "build/native/interfaces/texture.rs",
        "src/shared/fine_config.rs",
        "build/native/cache.rs",
        "build/native/source.rs",
        "build/native/program.rs",
        "build/native/dxc.rs",
        "build/native/toolchain.rs",
        "build/native/spirv.rs",
        "build/native/dxil_reflection.rs",
    ] {
        println!("cargo:rerun-if-changed={}", root.join(file).display());
    }
    let os = env::var("CARGO_CFG_TARGET_OS").map_err(io::Error::other)?;
    let mut targets = Vec::new();
    if cfg!(feature = "dx12") && os == "windows" {
        targets.push("dxil");
    }
    if cfg!(feature = "vulkan") && (os == "windows" || os == "linux") {
        targets.push("spirv");
    }
    let mut declarations =
        String::from("pub static SHADER_ARTIFACTS: &[NativeShaderArtifact] = &[\n");
    let mut manifest = Vec::new();
    #[cfg(feature = "metal")]
    if os == "macos" {
        metal_catalog::generate(&root, &out, &mut declarations, &mut manifest)?;
    }
    if !targets.is_empty() {
        let user_cache = if cfg!(windows) {
            env::var_os("LOCALAPPDATA").map(PathBuf::from)
        } else {
            env::var_os("XDG_CACHE_HOME")
                .map(PathBuf::from)
                .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))
        };
        let roots = toolchain::cache_roots(
            &root,
            &out,
            &env::var("TARGET").map_err(io::Error::other)?,
            user_cache,
        );
        let explicit = env::var_os("TILEINK_NATIVE_DXC_PATH").map(PathBuf::from);
        let compiler = Dxc::discover(&toolchain::resolve(explicit, &roots)?)?;
        // Graphics entry points have vertex/pixel interfaces, so they must
        // never go through the compute catalog or its reflection contract.
        let read = |name: &str| {
            println!("cargo:rerun-if-changed=src/shaders/{name}");
            std::fs::read_to_string(root.join("src/shaders").join(name))
        };
        let target_triple = env::var("TARGET").map_err(io::Error::other)?;
        let cache_root = env::var_os("TILEINK_NATIVE_SHADER_CACHE_DIR").map_or_else(
            || {
                env::var_os("CARGO_TARGET_DIR")
                    .map_or_else(|| root.join("target"), PathBuf::from)
                    .join("tileink-native-shaders")
            },
            PathBuf::from,
        );
        let cache = ShaderCache::new(if cache_root.is_absolute() {
            cache_root
        } else {
            root.join(cache_root)
        });
        let pbr = read("surface.hlsl")?
            .replace("/* STREAM MATH */", &read("stream_math.hlsli")?)
            .replace("/* STREAM RESOLVE */", &read("stream_resolve.hlsli")?)
            .replace("/* LIGHTING */", &read("lighting.hlsli")?)
            .replace("/* BRDF */", &read("surface_brdf.hlsli")?)
            .replace("/* SURFACE */", &read("surface.hlsli")?)
            .replace("/* CAMERA DEPTH */", &read("camera_depth.hlsli")?);
        let blocks = format!("#define HAS_BLOCKS 1\n{pbr}");
        for (prefix, source) in [
            ("", read("viewport.hlsl")?),
            ("surface_", format!("#define FIXED_MATERIAL 1\n{pbr}")),
            ("blocks_", format!("#define FIXED_MATERIAL 1\n{blocks}")),
            (
                "surface_guides_",
                format!("#define RECONSTRUCTION_GUIDES 1\n#define FIXED_MATERIAL 1\n{pbr}"),
            ),
            (
                "blocks_guides_",
                format!("#define RECONSTRUCTION_GUIDES 1\n#define FIXED_MATERIAL 1\n{blocks}"),
            ),
            (
                "graph_guides_",
                format!("#define RECONSTRUCTION_GUIDES 1\n{pbr}"),
            ),
            (
                "graph_blocks_guides_",
                format!("#define RECONSTRUCTION_GUIDES 1\n{blocks}"),
            ),
            ("resolve_", format!("#define VISIBILITY_RESOLVE 1\n{pbr}")),
            (
                "resolve_fixed_",
                format!("#define VISIBILITY_RESOLVE 1\n#define FIXED_MATERIAL 1\n{pbr}"),
            ),
            (
                "resolve_fixed_blocks_",
                format!("#define VISIBILITY_RESOLVE 1\n#define FIXED_MATERIAL 1\n{blocks}"),
            ),
            (
                "resolve_fixed_guides_",
                format!(
                    "#define RECONSTRUCTION_GUIDES 1\n#define VISIBILITY_RESOLVE 1\n#define FIXED_MATERIAL 1\n{pbr}"
                ),
            ),
            (
                "resolve_fixed_blocks_guides_",
                format!(
                    "#define RECONSTRUCTION_GUIDES 1\n#define VISIBILITY_RESOLVE 1\n#define FIXED_MATERIAL 1\n{blocks}"
                ),
            ),
            (
                "resolve_blocks_",
                format!("#define VISIBILITY_RESOLVE 1\n{blocks}"),
            ),
            (
                "resolve_guides_",
                format!("#define VISIBILITY_RESOLVE 1\n#define RECONSTRUCTION_GUIDES 1\n{pbr}"),
            ),
            (
                "resolve_blocks_guides_",
                format!("#define VISIBILITY_RESOLVE 1\n#define RECONSTRUCTION_GUIDES 1\n{blocks}"),
            ),
            ("graph_", pbr),
            ("graph_blocks_", blocks),
        ] {
            for &target in &targets {
                for (entry, profile) in [("vertex_main", "vs_6_0"), ("fragment_main", "ps_6_0")] {
                    if !matches!(prefix, "" | "surface_" | "resolve_") && entry == "vertex_main" {
                        continue;
                    }
                    let mut flags = Dxc::flags(target, entry)?;
                    flags[1] = profile.into();
                    if target == "spirv" && entry == "vertex_main" {
                        flags.push("-fvk-invert-y".into());
                    }
                    // Graphics permutations have no compute ABI. Cache their fully
                    // expanded source and exact toolchain/flags as a separate family.
                    let recipe = serde_json::to_vec(&(
                        "viewport-v1",
                        &target_triple,
                        target,
                        &flags,
                        &compiler.identity,
                    ))?;
                    let key = CacheKey::new(&[&recipe, source.as_bytes()]);
                    let artifact = cache.get_or_compile(
                        &key,
                        |bytes| Ok(dxc::validate_container(target, bytes).is_ok()),
                        || compiler.compile(&source, &flags, &out.join("viewport"), target),
                    )?;
                    dxc::validate_container(target, &artifact.bytes)?;
                    write_changed(
                        &out.join(format!("{prefix}{entry}.{target}")),
                        &artifact.bytes,
                    )?;
                }
            }
        }
        for path in compiler.identity["files"]
            .as_object()
            .ok_or_else(|| io::Error::other("missing DXC file identity"))?
            .keys()
        {
            println!("cargo:rerun-if-changed={path}");
        }
        for &(family, source) in program::FAMILIES {
            let program::Prepared {
                graph,
                description,
                abi,
            } = program::prepare(&root, family, source)?;
            for &target in &targets {
                for entry in description.entries.keys().map(String::as_str) {
                    let flags = Dxc::flags(target, entry)?;
                    let recipe = serde_json::json!({"schema":1,"language":"hlsl","target":target,"target_triple":target_triple,
                    "entry":entry,"variant":family,"flags":flags,"abi_sha256":digest(&abi),
                    "toolchain":compiler.identity,"sources":graph.files,"cumsum_chunk_size":crate::gpu_constants::get("CUMSUM_CHUNK_SIZE")});
                    let recipe_bytes = serde_json::to_vec(&recipe)?;
                    let key = CacheKey::new(&[&recipe_bytes, graph.expanded.as_bytes()]);
                    let work = out.join("native-work").join(key.hex());
                    let artifact = cache.get_or_compile(
                        &key,
                        |_| Ok(true),
                        || compiler.compile(&graph.expanded, &flags, &work, target),
                    )?;
                    dxc::validate_container(target, &artifact.bytes)?;
                    if target == "spirv" {
                        spirv::validate(&artifact.bytes, entry, &description)?;
                    } else {
                        let reflection = compiler.reflect_dxil(&artifact.bytes, &work)?;
                        dxil_reflection::validate(&reflection, entry, &description)?;
                    }
                    let output = out.join(format!("native-{entry}.{target}"));
                    write_changed(&output, &artifact.bytes)?;
                    let workgroup = format!("{:?}", description.workgroup);
                    let bindings = abi::binding_declarations(&description, entry)?;
                    let _ = writeln!(
                        declarations,
                        "NativeShaderArtifact {{ format: {target:?}, entry: {entry:?}, cache_key: {:?}, workgroup: {workgroup}, bindings: {bindings}, bytes: include_bytes!({:?}) }},",
                        key.hex(),
                        output
                    );
                    manifest.push(serde_json::json!({"key":key.hex(),"artifact_sha256":digest(&artifact.bytes),"recipe":recipe}));
                    println!(
                        "native shader {target}/{entry}: {}",
                        if artifact.hit {
                            "cache hit"
                        } else {
                            "compiled"
                        }
                    );
                }
            }
        }
    }
    declarations.push_str("];\n");
    write_changed(
        &out.join("tileink_native_artifacts.rs"),
        declarations.as_bytes(),
    )?;
    write_changed(
        &out.join("tileink_native_artifacts.json"),
        &serde_json::to_vec_pretty(&manifest)?,
    )
}

fn write_changed(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if fs::read(path).ok().as_deref() != Some(bytes) {
        fs::write(path, bytes)?;
    }
    Ok(())
}
