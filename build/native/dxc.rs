//! Validated DXC toolchain and target-specific recipes. Discovery never downloads tools.
use crate::hex;

use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
    process::Command,
};

pub struct Dxc {
    executable: PathBuf,
    pub identity: serde_json::Value,
}

impl Dxc {
    pub fn discover(path: &Path) -> io::Result<Self> {
        if !path.is_absolute() {
            return Err(io::Error::other("native DXC path must be absolute"));
        }
        let executable = path.canonicalize()?;
        let version = run(Command::new(&executable).arg("--version"), "DXC version")?;
        let mut files = BTreeMap::new();
        let parent = executable
            .parent()
            .ok_or_else(|| io::Error::other("DXC executable has no parent directory"))?;
        let (compiler_name, validator_name) = if cfg!(windows) {
            ("dxcompiler.dll", "dxil.dll")
        } else if cfg!(target_os = "macos") {
            ("libdxcompiler.dylib", "libdxil.dylib")
        } else {
            ("libdxcompiler.so", "libdxil.so")
        };
        let adjacent = parent.join(compiler_name);
        // Unix packages may use a sibling lib directory. The compiler is required.
        let compiler = if cfg!(windows) || adjacent.is_file() {
            adjacent
        } else {
            parent.join("../lib").join(compiler_name).canonicalize()?
        };
        // DXC selects an external validator when present, otherwise its built-in
        // validator. Both the library bytes and its absence affect cache identity.
        let validator = compiler.with_file_name(validator_name);
        for (input, optional) in [
            (executable.clone(), false),
            (compiler, false),
            (validator, true),
        ] {
            let hash = match fs::read(&input) {
                Ok(bytes) => digest(&bytes),
                Err(error) if optional && error.kind() == io::ErrorKind::NotFound => {
                    "absent".to_owned()
                }
                Err(error) => {
                    return Err(io::Error::other(format!(
                        "toolchain input {}: {error}",
                        input.display()
                    )));
                }
            };
            files.insert(input.to_string_lossy().into_owned(), hash);
        }
        let identity =
            serde_json::json!({"version":String::from_utf8_lossy(&version),"files":files});
        Ok(Self {
            executable,
            identity,
        })
    }

    pub fn reflect_dxil(&self, bytes: &[u8], work: &Path) -> io::Result<String> {
        fs::create_dir_all(work)?;
        let path = work.join("validate.dxil");
        fs::write(&path, bytes)?;
        let text = run(
            Command::new(&self.executable).arg("-dumpbin").arg(&path),
            "DXIL reflection",
        )?;
        String::from_utf8(text)
            .map_err(|e| io::Error::other(format!("DXIL reflection encoding: {e}")))
    }

    pub fn flags(target: &str, entry: &str) -> io::Result<Vec<String>> {
        let mut args = vec![
            "-T", "cs_6_0", "-E", entry, "-HV", "2021", "-Ges", "-WX", "-O3",
        ];
        match target {
            // DXIL precise FMad is non-fused, unlike WGSL fma. Do not force
            // global -Gis here; explicit shader products protect required rounds.
            "dxil" => (),
            // SPIR-V keeps explicit Fma while forbidding implicit contraction.
            "spirv" => args.extend(["-Gis", "-spirv", "-fspv-target-env=vulkan1.1"]),
            _ => return Err(io::Error::other("unknown DXC shader target")),
        }
        Ok(args.into_iter().map(str::to_owned).collect())
    }

    pub fn compile(
        &self,
        source: &str,
        flags: &[String],
        work: &Path,
        target: &str,
    ) -> io::Result<Vec<u8>> {
        fs::create_dir_all(work)?;
        let input = work.join("expanded.hlsl");
        let output = work.join(format!("shader.{target}"));
        fs::write(&input, source)?;
        run(
            Command::new(&self.executable)
                .args(flags)
                .arg(&input)
                .arg("-Fo")
                .arg(&output),
            &format!("native shader {target}, flags {flags:?}"),
        )?;
        let bytes = fs::read(&output)?;
        validate_container(target, &bytes)?;
        Ok(bytes)
    }
}

pub fn validate_container(target: &str, bytes: &[u8]) -> io::Result<()> {
    let valid = match target {
        "dxil" => {
            bytes.len() >= 32
                && &bytes[..4] == b"DXBC"
                && u32::from_le_bytes(std::array::from_fn(|i| bytes[24 + i])) as usize
                    == bytes.len()
        }
        "spirv" => {
            bytes.len() >= 20
                && bytes.len().is_multiple_of(4)
                && bytes[..4] == [3, 2, 35, 7]
                && bytes[16..20] == [0; 4]
        }
        _ => false,
    };
    if valid {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "invalid {target} shader container"
        )))
    }
}

pub fn digest(bytes: &[u8]) -> String {
    hex::encode(&Sha256::digest(bytes))
}

fn run(command: &mut Command, context: &str) -> io::Result<Vec<u8>> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // DXC is a console application. GUI hosts need its captured output
        // without allocating a console for discovery or shader compilation.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let result = command
        .output()
        .map_err(|e| io::Error::other(format!("{context}: {e}")))?;
    if !result.status.success() {
        return Err(io::Error::other(format!(
            "{context}: {}\n{}\n{}",
            result.status,
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        )));
    }
    let mut output = result.stdout;
    output.extend(result.stderr);
    Ok(output)
}

#[cfg(all(test, windows))]
#[test]
fn dxc_child_has_no_console() {
    const PROBE: &str = "TILEINK_DXC_CONSOLE_TEST_CHILD";
    const MARKER: &str = "DXC console probe passed";
    if std::env::var_os(PROBE).is_some() {
        use std::ffi::c_void;
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetConsoleWindow() -> *mut c_void;
        }
        #[link(name = "user32")]
        unsafe extern "system" {
            fn IsWindowVisible(window: *mut c_void) -> i32;
        }
        // A pseudoconsole can still have an HWND for its message queue.
        // SAFETY: both functions only query the current console window.
        unsafe {
            let console = GetConsoleWindow();
            assert!(console.is_null() || IsWindowVisible(console) == 0);
        }
        println!("{MARKER}");
        return;
    }

    let name = concat!(module_path!(), "::dxc_child_has_no_console");
    let name = name.split_once("::").map_or(name, |(_, rest)| rest);
    let output = run(
        Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name, "--nocapture"])
            .env(PROBE, "1"),
        "DXC console probe",
    )
    .unwrap();
    assert!(String::from_utf8_lossy(&output).contains(MARKER));
}
