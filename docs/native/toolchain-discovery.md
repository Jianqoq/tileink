# Native DXC discovery

Native DX12 and Vulkan builds compile built-in HLSL during the Cargo build. Their embedded kernels do not invoke DXC at runtime. Application-provided HLSL from `ShaderProgram` or `ShaderKernel` compiles when its native pipeline is first created and requires the same pinned DXC toolchain at runtime.

Compiler selection order:

1. `TILEINK_NATIVE_DXC_PATH`, requiring an absolute path. An invalid explicit override fails instead of silently selecting another compiler.
2. Cargo's effective target output directory under `toolchains/dxc-v1.8.2502`, checking a target-triple directory before the shared target directory.
3. The Tileink package's `target/toolchains/dxc-v1.8.2502`.
4. The user's `tileink/toolchains/dxc-v1.8.2502` cache under `%LOCALAPPDATA%` on Windows, or `$XDG_CACHE_HOME` / `$HOME/.cache` on Linux.

Windows uses `bin/x64/dxc.exe` or `bin/arm64/dxc.exe` for an ARM64 build host; Linux uses `bin/dxc`. Companion compiler libraries must be installed with the release. The compiler version and binaries participate in shader cache identity. Discovery does not download tools. Missing tools report the searched paths and override variables.

DX12 can use a separate runtime compiler for the [Local continuation shader](live-rays.md) on devices with hardware shader execution reordering (SER). Set `TILEINK_NATIVE_SER_DXC_PATH` to the absolute path of a compatible DXC 1.9 or newer executable. Only batches with an eligible continuation consult this override. The usual compiler still handles the first lighting pass, Vulkan, application shaders and Cargo builds. An invalid explicit path fails discovery. A valid compiler with an older or unrecognized version leaves this shader on the regular compiler and Shader Model 6.5. Without the override, the regular compiler can enable SER if its version supports Shader Model 6.9.

Run `cargo test --release --test native_toolchain_discovery -- --test-threads=1` to verify precedence, spaces in paths, overrides, consumer roots, and target triples.
