# Native DXC discovery

Native DX12 and Vulkan builds compile built-in HLSL during the Cargo build. Their embedded kernels do not invoke DXC at runtime. Application-provided HLSL from `ShaderProgram` or `ShaderKernel` compiles when its native pipeline is first created and requires the same pinned DXC toolchain at runtime.

Compiler selection order:

1. `TILEINK_NATIVE_DXC_PATH`, requiring an absolute path. An invalid explicit override fails instead of silently selecting another compiler.
2. Cargo's effective target output directory under `toolchains/dxc-v1.8.2502`, checking a target-triple directory before the shared target directory.
3. The Tileink package's `target/toolchains/dxc-v1.8.2502`.
4. The user's `tileink/toolchains/dxc-v1.8.2502` cache under `%LOCALAPPDATA%` on Windows, or `$XDG_CACHE_HOME` / `$HOME/.cache` on Linux.

Windows uses `bin/x64/dxc.exe` or `bin/arm64/dxc.exe` for an ARM64 build host; Linux uses `bin/dxc`. Companion compiler libraries must be installed with the release. The compiler version and binaries participate in shader cache identity. Discovery does not download tools. Missing tools report the searched paths and override variables.

On Windows, DXC probes, compilation, and reflection capture output without allocating a console window. [Microsoft process creation flags](https://learn.microsoft.com/en-us/windows/win32/procthread/process-creation-flags) · [Rust CommandExt](https://doc.rust-lang.org/std/os/windows/process/trait.CommandExt.html)

## Windows DX12 performance runs

Windows x64 MSVC builds of Tileink Demo, the Blender worker and the shared GPU exercise harness request Agility 620 automatically. This also applies to `--no-default-features --features dx12`. The executable delay-loads D3D12 and sets its [application SDK exports](https://microsoft.github.io/DirectX-Specs/d3d/D3D12Redistributable.html) once before the loader starts. NGX and the application use the same runtime. Imported devices and hosts that embed the renderer keep their own runtime selection. Validation runs keep the system debug layer.

Install the signed x64 `D3D12Core.dll` from Microsoft.Direct3D.D3D12 1.620.1 under `%LOCALAPPDATA%\tileink\toolchains\Tileink.D3D12.620` or in `Tileink.D3D12.620` beside the executable. A missing local file can be staged from the user cache. Both locations are checked against the retail SHA-256. Existing files are never replaced. Missing, damaged or mismatched files fall back to the system runtime. Set `TILEINK_DX12_SYSTEM_RUNTIME=1` to force the system path. These files stay local.

Record the loaded SDK and compiler overrides with each performance run. The Demo report includes `dx12.loaded_sdk`, `dx12.requested_sdk`, cache availability and override paths. The shared test host prints the requested and loaded versions to stderr. A cache hit on disk alone does not establish hardware support. To check the actual loader on a configured machine, set `TILEINK_TEST_AGILITY=1` and run `cargo test --release --no-default-features --features dx12 --example reference_trace agility:: -- --test-threads=1`.

## Automatic compiler for DX12 shader execution reordering

Only the [Local continuation shader](live-rays.md) on DX12 devices that report DXR 1.2, Shader Model 6.9 and actual hardware reordering can select a second compiler. The first lighting pass, Vulkan, application shaders and Cargo builds keep their ordinary DXC. On Windows x64 the renderer's DX12 build can also use the 1.9 installation as its ordinary compiler if 1.8 is absent and no override was supplied.

1. An absolute `TILEINK_NATIVE_SER_DXC_PATH` takes precedence. An invalid explicit path fails discovery. Setting this to the ordinary DXC 1.8 executable pins the continuation to Shader Model 6.5.
2. In the absence of an override, an SM 6.9 capable regular compiler is reused.
3. Otherwise Tileink searches the same cache roots in the same order for `dxc-v1.9.2609`. Automatic discovery skips incomplete installations, failed probes and unrecognized versions. Without a compatible compiler the ordinary DXC builds the continuation as `lib_6_5` without SER. Shader compilation and validation errors remain visible.

Windows x64 CI installs both releases. For a Windows x64 checkout, run `python .github/actions/setup-dxc/install.py --ser` from the repository root to install only the optional compiler. The installer verifies the SHA-256 of the [Microsoft DXC v1.9.2609 release](https://github.com/microsoft/DirectXShaderCompiler/releases/tag/v1.9.2609) and extracts it under `target/toolchains/dxc-v1.9.2609`. To keep it across `cargo clean`, install that release in the user cache instead. Neither Cargo nor the renderer downloads the package.

Run `cargo test --release --test native_toolchain_discovery -- --test-threads=1` to verify precedence, spaces in paths, overrides, consumer roots, and target triples.
