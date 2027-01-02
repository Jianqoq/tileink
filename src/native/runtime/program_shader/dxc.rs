//! The same validated DXC toolchain and content cache used at build time.
//! Application source is compiled verbatim; compiler errors are returned.
#[allow(
    dead_code,
    reason = "Shared compiler helpers expose different entry points in standalone tests and backend builds."
)]
#[path = "../../../../build/native/abi.rs"]
mod abi;
#[allow(
    dead_code,
    reason = "Shared compiler helpers expose different entry points in standalone tests and backend builds."
)]
#[path = "../../../../build/native/dxc.rs"]
mod compiler;
#[allow(
    dead_code,
    reason = "Shared compiler helpers expose different entry points in standalone tests and backend builds."
)]
#[path = "../../../../build/native/dxil_reflection.rs"]
mod dxil_reflection;
#[allow(
    dead_code,
    reason = "Shared compiler helpers expose different entry points in standalone tests and backend builds."
)]
#[path = "../../../../build/native/spirv.rs"]
mod spirv;
#[path = "../../../../build/native/toolchain.rs"]
mod toolchain;
use super::{KernelExecution, NativeSource, Result, cache};
use std::{
    env,
    path::{Path, PathBuf},
};

#[path = "dxc/rtxdi_headers.rs"]
mod rtxdi_headers;

pub(crate) fn rtxdi_gi_available() -> bool {
    rtxdi_headers::load().is_ok()
}

impl crate::NativeContext {
    /// Set the host's locally installed RTXDI Include directory before any GI
    /// probe. The `TILEINK_RTXDI_INCLUDE` override takes priority when set.
    /// Only use an SDK directory trusted by the application as shader source.
    #[must_use]
    pub fn set_rtxdi_include_dir(path: &Path) -> bool {
        rtxdi_headers::set_include(path)
    }
}

pub(crate) struct Compiled {
    pub(crate) bytes: Vec<u8>,
    pub(crate) key: String,
}
// Compiler features and reflection must agree on the declared interface,
// including on hosts without a native DX12 or Vulkan binding layout.
pub(super) fn flags(source: &NativeSource, target: &str) -> Result<Vec<String>> {
    let mut flags = compiler::Dxc::flags(target, &source.entry)?;
    if source
        .text(false)?
        .lines()
        .take(12)
        .any(|line| line == "#define TILEINK_EXTERNAL_RTXDI_GI 1")
    {
        let headers = rtxdi_headers::load()?;
        flags.push("-I".into());
        flags.push(headers.path.clone());
        // Changes to the external includes must miss the shader cache even
        // when the bridge and the compiler executable have not changed.
        flags.push(format!("-DTILEINK_RTXDI_CONTENT_{}=1", headers.content));
    }
    if source
        .interface_bindings
        .iter()
        .any(|b| b.kind == crate::ShaderBindingKind::Acceleration)
    {
        flags[1] = "cs_6_5".into();
        if target == "spirv" {
            flags.push("-fspv-extension=SPV_KHR_ray_query".into());
            flags.push("-fspv-extension=SPV_EXT_descriptor_indexing".into());
        }
    }
    if source.execution == KernelExecution::ReorderableRayGeneration && target != "dxil" {
        return Err("reorderable ray generation requires DXR".into());
    }
    if source.execution.is_ray_generation() {
        if flags[1] != "cs_6_5" || source.workgroup != [8, 8, 1] {
            return Err("ray generation requires an 8x8 ray-query kernel".into());
        }
        // A ray-generation entry is exported from a library, without -E.
        flags[1] = "lib_6_5".into();
        let entry = flags
            .windows(2)
            .position(|pair| pair[0] == "-E" && pair[1] == source.entry.as_ref())
            .ok_or("missing compute entry flag")?;
        flags.drain(entry..entry + 2);
        if target == "spirv" {
            let env = flags
                .iter_mut()
                .find(|x| x.starts_with("-fspv-target-env="))
                .ok_or("missing Vulkan target")?;
            *env = "-fspv-target-env=vulkan1.2".into();
            flags.push("-fspv-extension=SPV_KHR_ray_tracing".into());
        }
    }
    if target == "dxil" {
        flags.push("-Gis".into());
    }
    Ok(flags)
}

// The pinned DXC 1.8 has no release SM 6.9 target. Older or unidentified
// compilers keep the original inline query implementation.
fn supports_sm69(version: &str) -> bool {
    let Some(version) = version.trim().strip_prefix("dxcompiler.dll: ") else {
        return false;
    };
    let mut parts = version.split(['.', '(', ' ']);
    matches!(
        (
            parts.next().and_then(|p| p.parse::<u32>().ok()),
            parts.next().and_then(|p| p.parse::<u32>().ok())
        ),
        (Some(1), Some(9..)) | (Some(2..), Some(_))
    )
}

pub(super) fn ser_compiler(
    path: &Path,
    current_version: &str,
    roots: &[PathBuf],
    explicit: Option<PathBuf>,
) -> std::io::Result<Option<compiler::Dxc>> {
    // Explicit overrides are authoritative, including a deliberate pin to 6.5.
    if let Some(other) = explicit {
        return if other == path {
            Ok(None)
        } else {
            compiler::Dxc::discover(&other).map(Some)
        };
    }
    if supports_sm69(current_version) {
        return Ok(None);
    }
    // This optional toolchain is only probed on a DXR device with SER. Skip
    // partial installs before starting dxc.exe, which needs its adjacent DLL.
    Ok(toolchain::candidates(roots, "dxc-v1.9.2609")
        .filter(|p| p != path && p.is_file() && p.with_file_name("dxcompiler.dll").is_file())
        .filter_map(|p| compiler::Dxc::discover(&p).ok())
        .find(|dxc| dxc.identity["version"].as_str().is_some_and(supports_sm69)))
}

// A ray queue can only be consumed by an SM 6.9 hit library. Keep the
// original pair of inline kernels when the optional compiler is absent.
#[cfg(feature = "dx12")]
pub(crate) fn has_hit_compiler() -> bool {
    static AVAILABLE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *AVAILABLE.get_or_init(|| probe_hit_compiler().unwrap_or(false))
}
#[cfg(feature = "dx12")]
fn probe_hit_compiler() -> Result<bool> {
    let tools = resolve_compilers(true)?;
    Ok(
        tools.alternate.as_ref().unwrap_or(&tools.compiler).identity["version"]
            .as_str()
            .is_some_and(supports_sm69),
    )
}
struct Compilers {
    compiler: compiler::Dxc,
    alternate: Option<compiler::Dxc>,
    user_cache: Option<PathBuf>,
}
fn resolve_compilers(need_ser: bool) -> Result<Compilers> {
    let user_cache = env::var_os("LOCALAPPDATA")
        .or_else(|| env::var_os("XDG_CACHE_HOME"))
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")));
    let roots = toolchain::cache_roots(
        Path::new(env!("CARGO_MANIFEST_DIR")),
        Path::new(env!("OUT_DIR")),
        env!("TILEINK_BUILD_TARGET"),
        user_cache.clone(),
    );
    let explicit = env::var_os("TILEINK_NATIVE_DXC_PATH").map(PathBuf::from);
    let path = toolchain::resolve(explicit, &roots)?;
    let compiler = compiler::Dxc::discover(&path)?;
    // Keep SPIR-V, the camera and ordinary DXIL on the pinned toolchain.
    // A process using both backends may provide a second DXC just for SER.
    let alternate = if need_ser {
        ser_compiler(
            &path,
            compiler.identity["version"].as_str().unwrap_or_default(),
            &roots,
            env::var_os("TILEINK_NATIVE_SER_DXC_PATH").map(PathBuf::from),
        )?
    } else {
        None
    };
    Ok(Compilers {
        compiler,
        alternate,
        user_cache,
    })
}
fn use_ser(execution: KernelExecution, version: &str) -> bool {
    execution == KernelExecution::ReorderableRayGeneration && supports_sm69(version)
}

#[test]
fn reorder_compiler_requires_sm69_release() {
    let current = "dxcompiler.dll: 1.9(5512-01b62ad4)(1.9.2609.5)";
    let resume = KernelExecution::ReorderableRayGeneration;
    assert!(use_ser(resume, current));
    assert!(use_ser(resume, "dxcompiler.dll: 1.10.0"));
    assert!(!use_ser(resume, "dxcompiler.dll: 1.8 - 1.9.0"));
    assert!(!use_ser(resume, "unknown 1.9"));
    assert!(!use_ser(KernelExecution::Compute, current));
    assert!(!use_ser(KernelExecution::RayGeneration, current));
    assert!(!use_ser(KernelExecution::ShaderObject, current));
}

// Never send Rc-backed application or device state to a compiler worker.
struct Job<'a> {
    text: &'a str,
    entry: &'a str,
    flags: Vec<String>,
    interface: abi::Interface,
    ray_generation: bool,
    ser: Option<&'a compiler::Dxc>,
}

/// Validate each required compiler once per non-empty set of misses. Repeating discovery
/// (including DLL hashing) and compiling serially can leave the GPU idle long
/// enough to downclock between the first deformation and visibility submissions.
/// Rediscover on the next batch so toolchain replacement still changes cache keys.
pub(crate) fn compile_batch(sources: &[&NativeSource], target: &str) -> Result<Vec<Compiled>> {
    if sources.is_empty() {
        return Ok(Vec::new());
    }
    // Invalid source and entry kinds must fail before probing either compiler.
    let mut jobs = sources
        .iter()
        .map(|source| -> Result<_> {
            Ok(Job {
                text: source.text(false)?,
                entry: &source.entry,
                flags: flags(source, target)?,
                ray_generation: source.execution.is_ray_generation(),
                interface: interface(source),
                ser: None,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let need_ser = target == "dxil"
        && sources
            .iter()
            .any(|s| s.execution == KernelExecution::ReorderableRayGeneration);
    let Compilers {
        compiler,
        alternate,
        user_cache,
    } = resolve_compilers(need_ser)?;
    let ser = alternate.as_ref().unwrap_or(&compiler);
    let version = ser.identity["version"].as_str().unwrap_or_default();
    for (job, source) in jobs.iter_mut().zip(sources) {
        if use_ser(source.execution, version) {
            job.flags[1] = "lib_6_9".into();
            job.flags.push("-DTI_DXR_REORDER=1".into());
            job.ser = Some(ser);
        }
    }
    let root = super::cache_directory::shader_directory(user_cache);
    let cache = cache::ShaderCache::new(root);
    super::jobs::run(&jobs, true, |job| {
        compile_one(job, target, &compiler, &cache)
    })
}

fn compile_one(
    job: &Job<'_>,
    target: &str,
    default: &compiler::Dxc,
    cache: &cache::ShaderCache,
) -> Result<Compiled> {
    let Job {
        text,
        entry,
        flags,
        interface,
        ray_generation,
        ser,
    } = job;
    let compiler = ser.unwrap_or(default);
    let recipe = serde_json::to_vec(
        &serde_json::json!({"compiler":compiler.identity,"flags":flags,"target":target,"entry":entry}),
    )?;
    let key = cache::CacheKey::new(&[&recipe, text.as_bytes(), &interface.cache_bytes()]);
    let key_text = key.hex();
    let work = Work::new(&key_text);
    let validate = |bytes: &[u8]| -> std::io::Result<()> {
        compiler::validate_container(target, bytes)?;
        if target == "spirv" {
            if *ray_generation {
                return spirv::validate_ray_generation(bytes, entry, interface);
            }
            spirv::validate_user(bytes, entry, interface)
        } else if *ray_generation {
            dxil_reflection::validate_ray_generation(
                &compiler.reflect_dxil(bytes, &work.0)?,
                entry,
                interface,
            )
        } else {
            dxil_reflection::validate_user(
                &compiler.reflect_dxil(bytes, &work.0)?,
                entry,
                interface,
            )
        }
    };
    let artifact = cache.get_or_compile(
        &key,
        |bytes| {
            // A verified portable artifact has the exact source/toolchain/ABI
            // key. Reflection failures are errors, not a reason to retry DXC.
            validate(bytes)?;
            Ok(true)
        },
        || {
            let bytes = compiler.compile(text, flags, &work.0, target)?;
            validate(&bytes)?;
            Ok(bytes)
        },
    )?;
    Ok(Compiled {
        bytes: artifact.bytes,
        key: key_text,
    })
}
pub(crate) fn interface(source: &NativeSource) -> abi::Interface {
    use abi::{Field, Kind, Resource, Scalar};
    let fields: Vec<Field> = [
        "width",
        "height",
        "region_x0",
        "region_y0",
        "region_width",
        "region_height",
        "dispatch_width",
        "pixel_count",
        "compact_tiles",
        "active_tile_count",
        "tiles_width",
        "tiles_height",
        "inverse_xx",
        "inverse_yx",
        "inverse_xy",
        "inverse_yy",
        "inverse_tx",
        "inverse_ty",
        "sample_xx",
        "sample_yx",
        "sample_xy",
        "sample_yy",
        "sample_radius",
        "uniform_words",
        "output_x0",
        "output_y0",
        "output_width",
        "output_height",
    ]
    .into_iter()
    .enumerate()
    .map(|(i, name)| Field {
        name: name.into(),
        offset: i as u32 * 4,
        lanes: 1,
        scalar: if (12..23).contains(&i) {
            Scalar::F32
        } else {
            Scalar::U32
        },
    })
    .collect();
    let resources = source
        .interface_bindings
        .iter()
        .map(|b| {
            use crate::ShaderBindingKind as K;
            let (kind, size) = match b.kind {
                K::Config => (Kind::Uniform, 112),
                K::Uniform(n) => (Kind::Uniform, n),
                K::TextureArray => (Kind::TextureArray, 4),
                K::TextureTable(_) => (Kind::TextureTable, 4),
                K::ReadBuffer | K::GeometryTable(_) => (Kind::Read, 4),
                K::Acceleration => (Kind::Acceleration, 0),
                K::ReadWriteBuffer => (Kind::Write, 4),
                K::ReadWriteStructuredBuffer(stride) => (Kind::Write, stride),
                K::Texture => (Kind::Texture, 4),
                K::WriteTexture(crate::ShaderTextureFormat::R32Float)
                | K::ReadWriteTexture(crate::ShaderTextureFormat::R32Float) => {
                    (Kind::TextureWriteScalar, 4)
                }
                K::WriteTexture(crate::ShaderTextureFormat::Rg16Float)
                | K::ReadWriteTexture(crate::ShaderTextureFormat::Rg16Float) => {
                    (Kind::TextureWriteRg16, 4)
                }
                K::WriteTexture(crate::ShaderTextureFormat::Rgb10a2Unorm)
                | K::ReadWriteTexture(crate::ShaderTextureFormat::Rgb10a2Unorm) => {
                    (Kind::TextureWritePacked, 4)
                }
                K::WriteTexture(f) | K::ReadWriteTexture(f) => {
                    (Kind::TextureWrite, f.bytes_per_pixel() as u32)
                }
                K::Sampler => (Kind::Sampler, 0),
            };
            (
                b.name.clone(),
                Resource {
                    binding: b.slot,
                    kind,
                    size,
                    count: if let K::TextureTable(n) | K::GeometryTable(n) = b.kind {
                        n
                    } else {
                        1
                    },
                    fields: if b.kind == K::Config {
                        fields.clone()
                    } else {
                        vec![]
                    },
                    internal: false,
                },
            )
        })
        .collect::<std::collections::BTreeMap<_, _>>();
    let entries = std::collections::BTreeMap::from([(
        source.entry.to_string(),
        resources.keys().cloned().collect(),
    )]);
    abi::Interface {
        workgroup: source.workgroup,
        descriptor_set: 0,
        resources,
        entries,
    }
}
struct Work(PathBuf);
impl Work {
    fn new(key: &str) -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        Self(env::temp_dir().join(format!(
            "tileink-program-{}-{}-{key}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        )))
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
