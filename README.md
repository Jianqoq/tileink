# Tileink

Tileink is a tile-based GPU-compute 2D renderer for Rust. It provides immediate `Canvas` recording and a transactional `RetainedScene`, with paths, text, images, gradients, layers, masks, filters, and SVG.

## Backends

The default feature selects native DX12 on Windows. Select Vulkan on Windows or Linux, or Metal on macOS, with an exclusive feature build:

```sh
cargo test --release -- --test-threads=1
cargo test --release --no-default-features --features vulkan -- --test-threads=1
cargo test --release --no-default-features --features metal -- --test-threads=1
```

Successful Vulkan pipeline cache hits and cold pipeline creation are silent; creation failures return their normal error results.

Only one GPU backend feature may be enabled in a build. The native renderer owns its context, GPU resources, output textures, and submission receipts. `NativeContextOptions` can select a physical adapter and require API validation.

## Install

Add Tileink with `cargo add tileink@0.2`. The default feature is DX12. For Vulkan or
Metal, disable default features and enable the backend you use.

Tileink ships the same [pinned COSMIC Text source](https://github.com/Jianqoq/tileink/tree/main/third_party/cosmic-text)
in Git and on crates.io. The registry dependency is `tileink-cosmic-text`.
Applications sharing text buffers with Tileink should use Tileink's re-exported
text types or depend on the same snapshot.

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

## Development

- `cargo fmt --all`
- `cargo clippy --release --all-targets -- -D warnings` (Windows DX12; see [platform-specific commands](docs/development/clippy.md) for other profiles)
- `cargo test --release -- --test-threads=1`
- `scripts/ps1/run_svg_tests.ps1` on Windows, or `scripts/mac/run_svg_tests.sh` on macOS, renders the complete SVG fixture corpus through the native backend.
- `cargo build --release --examples` checks example targets.

Development documentation:

- [Clippy quality policy, exceptions, and complete audit reports](docs/development/clippy.md)
- [Scene model and rendering pipeline](website/docs/intro.md)
- [DXC toolchain discovery](docs/native/toolchain-discovery.md)
- [Shared native filter validation](docs/native/filter-tile-validation.md)
- [Conservative clip dispatch and bounded retained selection](docs/native/clip-tile-selection.md)

## License

Tileink's original code is available under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE).
See [Third-party notices](THIRD_PARTY_NOTICES.md) for the Skia-derived text coverage code,
the COSMIC Text snapshot, and the assets used in the source repository.
