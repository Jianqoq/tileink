# Native output contract

A native build selects exactly one of `dx12`, `vulkan`, or `metal`. `NativeContext` owns the selected device and queue. `NativeRenderer` records a `Canvas` or `RetainedScene` and submits it to a renderer-owned image, a native texture, or an imported host target.

An image output is a single-layer, single-mip, 2D RGBA8 UNORM image. `NativeImageSubmission::readback` waits for completion and yields premultiplied RGBA8 pixels. Target imports require matching device identity, size, format, and usage. The host controls presentation and must honor the returned submission receipt before reusing resources.

An explicit backend or physical adapter request never silently selects another device. API validation requests fail when validation is unavailable.

## Sampled input

`NativeRenderer::bind_texture` uses the same context and physical RGBA8 contract as native output. The bytes must contain premultiplied sRGB values. Each renderer owns its bindings. Removing a key restores transparent missing-image behavior. `image_resource` only inspects CPU images.

Tileink tracks accepted writes on this queue. A host updating an imported input must synchronize access, restore the tracked state and queue ownership, and publish a new `TextureContent::External` value or use `Volatile`. A content version provides no wait or signal. Reimport after changing the resource's state contract or externally modifying tracked output history. A sampled texture cannot also be the destination of the same render, including through a cloned handle or an independent import of the same native object.

Each accepted graph pass returns a receipt. Wait every receipt before releasing host resources. If recording fails partway through, the graph waits the accepted prefix and stops. Earlier GPU writes cannot be rolled back. The next execution starts from the first producer. See [texture exchange](docs/native/texture-exchange.md) for the per-pass contract.

## Compatibility and regression baselines

These additions target the 0.1.2 source API at `93529ce4`. Existing Canvas callers can keep using `insert_image`, `render` and `render_retained`. A 2D-only context does not create a graphics pipeline, depth buffer or scene. Adding a graph is optional. The Cargo package remains at 0.1.2 during development.

| Application | Independent example | Regression evidence |
| --- | --- | --- |
| 2D chart | `cargo run --release --example frame_inspector -- --baseline` | [Static, scrolling, local edit and backdrop results](docs/native/texture-exchange.md#windows-chart-results), SVG corpus and retained output comparisons |
| 3D only | `cargo run --release --example scene_scale` | [Full geometry, bounded LOD and two-view recovery](docs/native/scene-scale.md), [material studio reference](docs/native/physical-lighting.md) |
| 3D inside Canvas | `cargo run --release --example model_viewer` | [Viewport clipping and depth](tests/viewport.rs), [retained texture updates](tests/texture_input.rs) and [composition](tests/render_graph.rs) |
| Canvas on a mesh | `cargo run --release --example canvas_material` | The example checks zero new dirty tiles and upload bytes on the unchanged panel. |

- Select exactly one native feature. Windows supports DX12 or Vulkan. macOS uses Metal. The Linux Vulkan build currently checks shared code and shader compilation. APIs gated on `tileink_native_runtime` require a native runtime build.
- For static assets, `NativeTexture::upload_rgba8` takes a full, tightly packed, premultiplied sRGB image in top-to-bottom row order. It rejects a wrong byte count before queue submission. For live images, keep using the same GPU allocation and submit producers in order.
- Query `NativeContext::capabilities` before enabling optional graphics or GPU timestamps. An unsupported explicit request fails. A host may elect to keep a 2D view running. The lit path only removes shadows when `RenderSettings::allow_shadow_fallback` authorizes that budget decision. The returned frame reports the effective choice.
- One `Renderer3D` owns one view's working storage. Meshes and textures can be shared by views of the same logical device. A zero dimension pauses submission. A resize requires a matching output. Keep host-owned resources valid until all work using them has retired.
- The forward path writes depth. The lit path supports opaque and alpha-tested geometry, linear HDR lighting and SDR output. Neither path sorts translucent triangles. The host still owns presentation and color management outside this output contract.

The [Windows image baselines](docs/native/benchmarks/renderer-regression-windows-2026-12-13.json) pair example names with PNG hashes for both backends. Run the listed example in Release mode. For the six 2D screenshot examples pass the output filename after `--`. The other demos write to `target/` with default arguments. Compare `Get-FileHash -Algorithm SHA256` on the same backend and driver. On a different device, inspect coverage and colors using the semantic tests before drawing conclusions from a hash mismatch.

Run `cargo test --release --test texture_input --test render_graph --test viewport --test physical_lighting --test scene_scale -- --test-threads=1` for the public API cases. For other backends, add `--no-default-features --features vulkan` or `--no-default-features --features metal` before the first test selection. Coverage and machine-specific limits are recorded in the [validation notes](docs/native/texture-exchange.md#coverage).
