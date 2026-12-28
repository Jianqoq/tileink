# Tileink

Tileink is a tile-based GPU renderer for Rust. It provides immediate `Canvas` recording and a transactional `RetainedScene`, with paths, text, images, gradients, layers, masks, filters, and SVG. An optional indexed 3D viewport shares native textures with both 2D paths.

The native `Renderer3D` renders unlit meshes, material graphs, particles, sky, ocean and fog without a Bevy dependency. [bevy_tileink](https://github.com/Jianqoq/bevy_tileink/blob/main/README.md) adapts Bevy worlds for [Studio](https://github.com/Jianqoq/tileink_viewer/blob/main/README.md) and the [runtime and games](https://github.com/Jianqoq/tileink_runtime). Check out the private application repositories alongside Tileink when using the sibling paths below.

Use [Tileink Demo](https://github.com/Jianqoq/tileink_demo) on Windows to load [local scene packages](scripts/blender/README.md#standalone-scene-player-on-windows), fly through a full-window scene, or benchmark the renderer without an interface. Start it with `cargo run --release --manifest-path ../tileink_demo/Cargo.toml`. F12 toggles the settings overlay.

Tileink’s [long-term goal](ROADMAP.md#项目长期目标) is to give high-quality offline rendering and real-time game rendering equal priority in its 3D renderer.

## Backends

Windows supports DX12 (default) and Vulkan. macOS uses Metal. Linux supports Vulkan shader compilation and shared-code checks. Native device execution currently requires Windows or macOS. Select one feature per build.

```sh
cargo test --release -- --test-threads=1
cargo test --release --no-default-features --features vulkan -- --test-threads=1
cargo test --release --no-default-features --features metal -- --test-threads=1
```

Successful Vulkan pipeline cache hits and cold pipeline creation are silent; creation failures return their normal error results.

Only one GPU backend feature may be enabled in a build. The native renderer owns its context, GPU resources, output textures, and submission receipts. `NativeContextOptions` can select a physical adapter and require API validation.

## Render an image

```rust
use peniko::{Color, kurbo::Rect};
use tileink::{Canvas, NativeBackend, NativeRenderer, Radius};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut canvas = Canvas::new(640, 360, 1.0);
    canvas.push_rect(Rect::new(48.0, 48.0, 280.0, 180.0), Radius::all(24.0), Color::from_rgb8(91, 83, 255));
    let mut renderer = NativeRenderer::new(NativeBackend::Dx12, 640, 360)?;
    renderer.render_to_image(&canvas)?.readback()?.save("out.png")?;
    Ok(())
}
```

Choose `NativeBackend::Vulkan` or `NativeBackend::Metal` with the corresponding Cargo feature and platform. To render directly into a host target, use `NativeRenderer::render_to_target`; see `examples/native_window/`. For long-lived scenes, see [retained scenes](RETAINED_SCENE.md).

Consumers that place recorded canvases can use `Canvas::recorded_paint_bounds` to query
their logical paint extent, including clips and effects. GPU damage remains pixel-aligned.
At a fractional device scale, deriving a layout origin from the integer damage rectangle
can shift the origin to the previous logical pixel. The geometry query preserves fractional
edges where the recorder retains them and runs only when requested.

## Texture exchange and 3D

The [point-sampled atlas API](docs/native/point-path.md) extends native path tracing with application-supplied material evaluation, textured emission, sky radiance and medium boundaries.

The [Blender extension](scripts/blender/README.md) provides a Tileink viewport and final renders on Windows. The [native ray plugin API](docs/native/render-plugins.md) exposes per-view reconstruction and ordered linear effects. It supports raw output and native DLSS Ray Reconstruction with RTXPT-style guides.

Open the [interactive model viewer](https://github.com/Jianqoq/tileink_viewer/blob/main/README.md) with `cargo run --release --manifest-path ../tileink_viewer/Cargo.toml`. The independent application uses native gfx_ui and Shadcn controls. It accepts GLB, glTF, OBJ with MTL, and ASCII or binary STL. Its desktop and importer dependencies stay out of the renderer crate.

Run `cargo run --release --example texture_producer` to sample a moving GPU input in two rounded rectangles. The [native rendering guide](docs/native/texture-exchange.md) covers content versions, synchronization, graph lifetimes and the viewport API.

- `cargo run --release --example model_viewer` saves `target/model-viewer.png`. Add `-- --no-blur` for a sharp overlay or `-- --capture --frames 96` for an animated PNG.
- `cargo run --release --example canvas_material` maps a retained instrument panel onto a rotating mesh.
- `cargo run --release --example scene_scale` compares [3D detail levels and resource budgets](docs/native/scene-scale.md) without a Canvas. Append `-- --stress 16384` for the two-view endurance check.
- `cargo run --release --example material_studio` renders [unlit material colors](docs/native/surface-materials.md).
- `cargo run --release --example frame_inspector -- --baseline --gpu` reports warm CPU and GPU timing separately.

## Development

- `cargo fmt --all`
- `cargo clippy --release --all-targets -- -D warnings` (Windows DX12; see [platform-specific commands](docs/development/clippy.md) for other profiles)
- `cargo test --release -- --test-threads=1`
- `scripts/ps1/run_svg_tests.ps1` on Windows, or `scripts/mac/run_svg_tests.sh` on macOS, renders the complete SVG fixture corpus through the native backend.
- `cargo build --release --examples` checks example targets.

Development documentation:

- [2D and 3D research, implementation and asset credits](CREDITS.md)
- [Clippy quality policy, exceptions, and complete audit reports](docs/development/clippy.md)
- [Scene model and rendering pipeline](website/docs/intro.md)
- [Native API compatibility and regression baselines](NATIVE_API_CONTRACT.md#compatibility-and-regression-baselines)
- [DXC toolchain discovery](docs/native/toolchain-discovery.md)
- [Shared native filter validation](docs/native/filter-tile-validation.md)
- [Conservative clip dispatch and bounded retained selection](docs/native/clip-tile-selection.md)

Licensed under MIT or Apache-2.0.
