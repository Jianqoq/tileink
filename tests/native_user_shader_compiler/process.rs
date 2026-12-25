use super::{KernelExecution, NativeSource, compile, runtime_dxc};
use std::{fs, path::Path, process::Command, rc::Rc};
use tileink::{ShaderBinding, ShaderBindingKind};

const SOURCE: &str = "RWByteAddressBuffer destination : register(u3); [numthreads(256,1,1)] void paint() { destination.Store(0, 1); }";

const fn compiler_library() -> &'static str {
    if cfg!(windows) {
        "dxcompiler.dll"
    } else if cfg!(target_os = "macos") {
        "libdxcompiler.dylib"
    } else {
        "libdxcompiler.so"
    }
}

const fn validator_library() -> &'static str {
    if cfg!(windows) {
        "dxil.dll"
    } else if cfg!(target_os = "macos") {
        "libdxil.dylib"
    } else {
        "libdxil.so"
    }
}

fn in_worker(name: &str, run: impl FnOnce(&Path)) {
    if let Some(root) = std::env::var_os("TILEINK_DXC_PROCESS_TEST_ROOT") {
        run(Path::new(&root));
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let compiler = root
        .path()
        .join(if cfg!(windows) { "dxc.exe" } else { "dxc" });
    let output = Command::new("rustc")
        .args(["--edition=2024", "-O"])
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/support/dxc_process.rs"))
        .arg("-o")
        .arg(&compiler)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    fs::write(
        root.path().join(compiler_library()),
        b"compiler identity fixture",
    )
    .unwrap();
    if cfg!(windows) {
        fs::write(root.path().join("dxil.dll"), b"validator identity fixture").unwrap();
    }
    fs::write(root.path().join("mode"), "valid").unwrap();
    let output = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", &format!("process::{name}"), "--test-threads=1"])
        .env("TILEINK_DXC_PROCESS_TEST_ROOT", root.path())
        .env("TILEINK_NATIVE_DXC_PATH", compiler)
        .env("TILEINK_NATIVE_SHADER_CACHE_DIR", root.path().join("cache"))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn source(text: &str) -> NativeSource {
    NativeSource {
        execution: KernelExecution::Compute,
        entry: "paint".into(),
        workgroup: [256, 1, 1],
        hlsl: Some(text.into()),
        interface_bindings: Rc::from([ShaderBinding {
            name: "destination".into(),
            slot: 3,
            kind: ShaderBindingKind::ReadWriteBuffer,
        }]),
    }
}
fn compiles(root: &Path) -> usize {
    fs::read_to_string(root.join("calls"))
        .unwrap()
        .lines()
        .filter(|&line| line == "compile")
        .count()
}
fn cached_error(root: &Path, mode: &str, expected: &str) {
    let source = source(SOURCE);
    let first = compile(&source, "dxil").unwrap();
    fs::write(root.join("mode"), mode).unwrap();
    let error = compile(&source, "dxil").err().unwrap().to_string();
    assert!(error.contains(expected), "{error}");
    assert_eq!(
        compiles(root),
        1,
        "cached validation failure must not invoke compilation"
    );
    fs::write(root.join("mode"), "valid").unwrap();
    let reused = compile(&source, "dxil").unwrap();
    assert_eq!(first.key, reused.key);
    assert_eq!(first.bytes, reused.bytes);
    assert_eq!(compiles(root), 1);
}

#[cfg(windows)]
#[test]
fn ser_discovery_respects_overrides_and_skips_incomplete_or_old_compilers() {
    in_worker(
        "ser_discovery_respects_overrides_and_skips_incomplete_or_old_compilers",
        |root| {
            let ordinary = root.join("dxc.exe");
            let roots = [root.join("target cache"), root.join("user cache")];
            let candidate = |index: usize| {
                roots[index]
                    .join("dxc-v1.9.2609/bin")
                    .join(if cfg!(target_arch = "aarch64") {
                        "arm64"
                    } else {
                        "x64"
                    })
                    .join("dxc.exe")
            };
            let old = "dxcompiler.dll: 1.8.2502";
            let select = |version, override_path| {
                runtime_dxc::ser_compiler(&ordinary, version, &roots, override_path)
            };
            assert!(select(old, None).unwrap().is_none());
            for index in 0..2 {
                let exe = candidate(index);
                fs::create_dir_all(exe.parent().unwrap()).unwrap();
                fs::copy(&ordinary, exe).unwrap();
            }
            assert!(select(old, None).unwrap().is_none());
            assert!(
                !root.join("calls").exists(),
                "do not launch an incomplete install"
            );
            fs::copy(
                root.join("dxcompiler.dll"),
                candidate(1).with_file_name("dxcompiler.dll"),
            )
            .unwrap();
            assert!(
                select(old, None).unwrap().is_none(),
                "unknown compiler version"
            );
            fs::write(root.join("mode"), "sm69").unwrap();
            let dxc = select(old, None).unwrap().expect("complete cached DXC");
            assert_eq!(
                dxc.identity["version"].as_str().unwrap().trim(),
                "dxcompiler.dll: 1.9.2609.5"
            );
            assert!(select("dxcompiler.dll: 1.9.2609", None).unwrap().is_none());
            assert!(select(old, Some(ordinary.clone())).unwrap().is_none());
            assert!(select(old, Some(root.join("missing.exe"))).is_err());
        },
    );
}

#[test]
fn cached_reflection_process_errors_are_returned_without_recompiling() {
    in_worker(
        "cached_reflection_process_errors_are_returned_without_recompiling",
        |root| {
            cached_error(
                root,
                "reflection-failure",
                "deliberate reflection process failure",
            );
        },
    );
}
#[test]
fn cached_reflection_encoding_errors_are_returned_without_recompiling() {
    in_worker(
        "cached_reflection_encoding_errors_are_returned_without_recompiling",
        |root| cached_error(root, "invalid-encoding", "DXIL reflection encoding"),
    );
}
#[test]
fn cached_abi_errors_are_returned_without_recompiling() {
    in_worker(
        "cached_abi_errors_are_returned_without_recompiling",
        |root| cached_error(root, "wrong-abi", "DXIL workgroup"),
    );
}

#[test]
fn compiler_library_changes_invalidate_runtime_cache_identity() {
    in_worker(
        "compiler_library_changes_invalidate_runtime_cache_identity",
        |root| {
            let source = source(SOURCE);
            let initial = compile(&source, "dxil").unwrap();
            fs::write(root.join(compiler_library()), b"updated compiler library").unwrap();
            let updated = compile(&source, "dxil").unwrap();
            assert_ne!(initial.key, updated.key);
            assert_eq!(compiles(root), 2);
            fs::remove_file(root.join(compiler_library())).unwrap();
            assert!(compile(&source, "dxil").is_err());
            assert_eq!(compiles(root), 2, "missing libraries must fail discovery");
        },
    );
}

#[test]
fn validator_library_changes_and_presence_invalidate_runtime_cache_identity() {
    in_worker(
        "validator_library_changes_and_presence_invalidate_runtime_cache_identity",
        |root| {
            let source = source(SOURCE);
            let library = root.join(validator_library());
            fs::write(&library, b"validator identity fixture").unwrap();
            let initial = compile(&source, "dxil").unwrap();
            fs::write(&library, b"updated validator library").unwrap();
            let updated = compile(&source, "dxil").unwrap();
            assert_ne!(initial.key, updated.key);
            fs::remove_file(&library).unwrap();
            let absent = compile(&source, "dxil").unwrap();
            assert_ne!(initial.key, absent.key);
            assert_ne!(updated.key, absent.key);
            assert_eq!(compiles(root), 3);
            fs::write(&library, b"validator identity fixture").unwrap();
            assert_eq!(initial.key, compile(&source, "dxil").unwrap().key);
            assert_eq!(
                compiles(root),
                3,
                "restoring the library must reuse its cache"
            );
        },
    );
}
#[test]
fn runtime_cache_reuses_source_identity_recovers_truncation_and_never_caches_failures() {
    in_worker(
        "runtime_cache_reuses_source_identity_recovers_truncation_and_never_caches_failures",
        |root| {
            let initial = source(SOURCE);
            fs::write(root.join("mode"), "compile-failure").unwrap();
            assert!(
                compile(&initial, "dxil")
                    .err()
                    .unwrap()
                    .to_string()
                    .contains("deliberate compile process failure")
            );
            assert!(!root.join("cache").read_dir().unwrap().any(|entry| {
                entry
                    .unwrap()
                    .path()
                    .extension()
                    .is_some_and(|ext| ext == "shader")
            }));
            fs::write(root.join("mode"), "valid").unwrap();
            let first = compile(&initial, "dxil").unwrap();
            let cached = compile(&initial, "dxil").unwrap();
            assert_eq!(first.key, cached.key);
            assert_eq!(first.bytes, cached.bytes);
            assert_eq!(compiles(root), 2);
            fs::write(
                root.join("cache").join(format!("{}.shader", first.key)),
                b"truncated",
            )
            .unwrap();
            compile(&initial, "dxil").unwrap();
            assert_eq!(compiles(root), 3);
            let changed = compile(&source(&format!("{SOURCE}\n// changed")), "dxil").unwrap();
            assert_ne!(first.key, changed.key);
            assert_eq!(compiles(root), 4);
        },
    );
}

#[test]
fn one_compiler_identity_per_batch_and_stable_artifact_order() {
    in_worker(
        "one_compiler_identity_per_batch_and_stable_artifact_order",
        |root| {
            let first = source(SOURCE);
            let second = source(&format!("{SOURCE}\n// different shader"));
            let inputs = [&first, &second];
            let batch = runtime_dxc::compile_batch(&inputs, "dxil").unwrap();
            let calls = fs::read_to_string(root.join("calls")).unwrap();
            assert_eq!(calls.lines().filter(|&s| s == "version").count(), 1);
            assert_eq!(calls.lines().filter(|&s| s == "reflect").count(), 2);
            assert_eq!(compiles(root), 2);
            assert_ne!(batch[0].key, batch[1].key);
            for (shader, result) in inputs.into_iter().zip(batch) {
                assert_eq!(compile(shader, "dxil").unwrap().key, result.key);
            }
            assert_eq!(compiles(root), 2);
        },
    );
}
