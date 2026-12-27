# Sharing textures between Canvas and a 3D view

These APIs use one native context and its submission queue. Build with exactly one native backend. Only a viewport allocates a depth attachment. A Canvas-only application can continue using `insert_image` and `render_retained` without a graph or a 3D renderer.

## Import a host Vulkan queue for ray tracing

For a host that creates its own logical device, keep the instance, device, queue and loader alive through the owner in `ContextDescriptor`. Use `NativeContext::from_vulkan` for the existing conservative import. For ray queries use the unsafe [`NativeContext::from_vulkan_with_ray_queries`](../../src/native/interop/vulkan.rs) with `HostRayFeatures`. Populate the instance API version, extension names and individual bits from the device creation record. An enumeration of available extensions cannot establish what the host enabled. Ray queries, ray pipelines, invocation reordering, micromaps and reconstruction have separate requirements.

Serialize queue access and order writes and reads of the imported images on both sides. Wait for outstanding submissions before destroying the device or the images. If import fails, keep the host renderer in control. A client that uses the optional RR bridge can call unsafe `NativeContext::preload_ray_reconstruction` with a trusted absolute path before the first probe. Keep that library and its dependencies outside world data and resource packs. See the [Vulkan client measurements](experiments/minecraft-vulkan.md).

## Record a viewport from a UI widget

`Canvas::push_viewport(rect, size, sampling, producer)` records an immutable frame identity in the scene. The native renderer invokes its producer with the actual window context, checks the returned texture, and retains the allocation while that recording is resident. A new scene recording publishes the next frame. A move or an unrelated UI repaint reuses the existing texture. The producer owns queue receipts and must retire them. Provide distinct output textures for simultaneous views and never return the current Canvas target.

The [native viewer](https://github.com/Jianqoq/tileink/blob/0a055ce01454643c79a48ec3616212f798aa0d37/viewer/README.md) binds a `gfx_ui::elements::CanvasScene` to a `CanvasView`. Its producer shares the window device and hands the GPU result directly to Canvas. This avoids both per-frame CPU pixels and a second rendering device. Independent `Renderer3D` instances can use different antialiasing modes on one Canvas.

## Bind a producer to Canvas

Create the producer, renderer and output from the same `NativeContext`. Submit the producer before the consumer. In the following excerpt, the producer has already initialized `texture`.

```rust
use peniko::{Extend, kurbo::Rect};
use tileink::{Canvas, ImageKey, NativeRenderer, PatternSampling, TextureContent};

let mut renderer = NativeRenderer::with_context(&context, 640, 480)?;
let key = ImageKey::new(1);
renderer.bind_texture(key, &texture, TextureContent::Tracked)?;
let mut canvas = Canvas::new(640, 480, 1.);
let rect = Rect::new(20., 20., 620., 460.);
canvas.push_image_key(rect, key, Extend::Pad, PatternSampling::Bilinear);
let receipt = renderer.render_to_texture(&canvas, &output)?;
receipt.wait()?;
```

An input is a single-layer, single-sample 2D RGBA8 UNORM texture with one mip. Supply premultiplied sRGB colors. The renderer can validate storage but cannot infer color encoding from pixel values. Convert other encodings before binding. Each renderer owns its key table. Reuse a cloned texture handle for multiple bindings to the same native object. Keep every bound input distinct from the destination. Remove the binding before using that texture as an output on the same renderer.

| Content policy | When to use it |
| --- | --- |
| `Tracked` | Tileink submits all writes. Bind once and keep the scene unchanged across frames. |
| `External(version)` | A host also writes the texture. Rebind with a different value after each update. Tileink queue writes still advance independently. |
| `Volatile` | The producer cannot publish a reliable version. Redraw dependent regions on every frame. |

A version carries no synchronization. For host writes, wait for prior consumption, finish the producer, restore the imported state and queue ownership, then publish the version. Follow the backend import safety requirements. Reimport if the state contract changes or host writes invalidate an output's tracked history. Keep external allocations alive until all receipts complete. Within the context, ordered GPU work can be queued before waiting.

Texture metadata participates in image placement. The sampled resource is bound directly to the texture table. Content-only updates need no CPU pixel upload. Accepted queue writes invalidate all affected keys even with an unchanged scene version. Damage follows painter order through placement, clips, filter sampling and backdrop dependencies. Removing a key makes it transparent. Rebinding a CPU image uses the existing `insert_image` path. Failed frames retain pending damage for retry.

Target validation happens before the renderer switches retained scenes or advances their materialized versions. An invalid output rectangle previously threw away valid history even when the scene was unchanged. A rejected request for the same unchanged scene or an unrelated scene leaves that history intact. Failure to present edits to the active scene breaks scroll continuity. The next accepted frame rebuilds history before later translations can reuse pixels.

A translated retained blur group previously reused stale sampling bounds. Its plan key now includes the child bounds, and position patches run after the new draw records are synchronized. The regression compares incremental pixels against forced rasterization and a fresh renderer.

## Execute an ordered graph

Construct `RenderGraph::new(&context, &resources, passes)` once. A `GraphPass` names a stage, ordered read slots and one output slot. On each frame, call `graph.execute([width, height], &imports, submit)`. Supply the imported textures in declaration order.

- `GraphResource::Imported` belongs to the caller. Inputs with no writer must already be initialized.
- `Persistent` keeps its allocation across frames of equal size. A retained Canvas can use it for its output history. A rejected import or attachment size leaves the previous allocation intact.
- `Temporary` can share storage after its last reader. Never carry its contents into a later frame. All internal slots need producers, including persistent slots.

The graph preserves pass order, rejects forward dependencies, duplicate writers and read/write feedback, and validates imports before recording. For `Graphics`, `Canvas` and `Compute`, the callback must submit exactly the declared work on the graph context using `PassBindings` and return the receipt. The graph cannot inspect application shader behavior. Built-in `Copy` consumes one matching input. `Composite` takes the background first, then the foreground, and computes premultiplied source-over. All outputs and built-in inputs have the frame extent.

For premultiplied RGBA8 source-over, each channel is the front byte plus the nearest integer to `back × (255 − front_alpha) / 255`. The shader explicitly rounds before writing the normalized image. Implicit device conversion previously changed some results by one byte. The composite test checks all 65,536 pairs of input alpha bytes.

Wait each returned receipt. On a failure the graph stops, waits for already accepted submissions and reports the error. Earlier writes remain visible. A retry starts from the first pass. See [the composition test](../../tests/render_graph.rs) for a changing background and a cached transparent UI. A backdrop blur must sample the changing background inside the Canvas pass so it participates in invalidation.

## Render a viewport

Use `context.capabilities()` to check the active queue and resource limits. Vulkan prefers a queue family supporting both graphics and compute. An earlier compute-only family could otherwise hide 3D support on the same GPU. A device offering only compute can still run 2D. An imported queue always keeps its host-selected family. In `tileink::scene3d`, upload an indexed triangle list once with `Mesh::new`. Instances borrow the mesh and their albedo texture. UV origin is top left, sampling is bilinear with clamped edges, and tint is straight RGBA. Change a transform or update a Canvas material without recreating geometry.

`View::camera` is a right-handed world-to-view matrix looking down negative Z. The vertical field of view is in radians. The first forward path renders depth-writing surfaces using a D32 depth test. Order-dependent transparency is outside this path.

`Renderer3D::render(&target, size, view, &instances)` returns `Ok(None)` for a zero dimension and leaves the texture unchanged. Nonzero sizes must match the target. DX12 and Vulkan use private color and depth attachments and one device-local color copy per view to preserve the existing host texture usage contract. Metal uses the target as the color attachment. No routine pass reads pixels through the CPU.

## Run the examples

```sh
cargo run --release --example texture_producer
cargo run --release --example model_viewer
cargo run --release --example model_viewer -- --no-blur
cargo run --release --example model_viewer -- --capture --frames 96
cargo run --release --example canvas_material
cargo run --release --example frame_inspector -- --baseline
cargo run --release --example frame_inspector -- --baseline --gpu
```

The demos save screenshots in `target/`. Only `--capture` requests a readback for every turntable frame and writes `target/turntable.png` as an animated PNG. The reverse example checks that the retained instrument panel uploads no new bytes and has no dirty tiles while the mesh rotates.

## Measurement and validation

Enable `set_gpu_timing(true)` on the context before cloning it into renderers and graphs. Call `wait_with_gpu_time()` on each receipt. A disabled timer or an empty frame without GPU work returns `None`. Time the normal CPU path separately with timestamps disabled. `FrameProfile` records CPU phases only.

### Windows chart results

The [measurement record](benchmarks/texture-exchange-windows-2026-12-12.json) includes first-frame timings, phase breakdowns, upload bytes and dirty tile counts. The chart uses the repository's frame inspector with a scrolling plot, a local text edit and a backdrop overlay. The [memory follow-up](benchmarks/scene-scale-windows-2026-12-13.json) adds samples after submission and before waiting. The largest observed values came from the backdrop case, 90,877,952 bytes on DX12 and 92,975,104 on Vulkan. These are per-process driver samples. A continuous device high-water mark and an external production host trace remain unmeasured.

On Windows 11 with an RTX 4090 and driver 32.0.16.1088, each run used 1920 × 1080, one renderer per case, 12 warmup frames and 96 samples. CPU columns give the median of six runs for each percentile, alternating execution order. Both builds used the same chart harness. The baseline used the `93529ce4` renderer and its ordinary wait method. The CPU interval ends at submission. GPU intervals come from a separate timestamp-enabled run of the new code. The baseline did not expose timestamps.

| Backend and workload | CPU before p50 / p95 (ms) | CPU after p50 / p95 (ms) | GPU after p50 / p95 (ms) |
| --- | ---: | ---: | ---: |
| DX12 static | 0.0003 / 0.0004 | 0.0003 / 0.0004 | No submission |
| DX12 scroll | 1.581 / 1.858 | 1.386 / 1.628 | 0.219 / 0.252 |
| DX12 edit | 0.355 / 0.439 | 0.183 / 0.258 | 0.046 / 0.047 |
| DX12 backdrop | 1.648 / 2.019 | 1.463 / 1.804 | 0.331 / 0.368 |
| Vulkan static | 0.0003 / 0.0004 | 0.0003 / 0.0004 | No submission |
| Vulkan scroll | 1.548 / 1.742 | 1.427 / 1.731 | 0.221 / 0.249 |
| Vulkan edit | 0.331 / 0.394 | 0.160 / 0.214 | 0.042 / 0.043 |
| Vulkan backdrop | 1.593 / 1.838 | 1.421 / 1.658 | 0.332 / 0.359 |

The initial implementation increased CPU encoding time on DX12. Profiling pointed to the existing per-frame scene scan. Occlusion now rejects draws whose conservative pixel bounds are too narrow or too short to cover even one whole tile before decoding the brush and SDF. Larger draws still require the complete opacity proof. Both backends preserved dirty tile and upload byte percentiles in all four cases. This comparison includes the scan optimization.

### Coverage

Run the focused suite with `cargo test --release --test texture_input --test render_graph --test viewport --test viewport_coverage --test scene_scale -- --test-threads=1` and the graph unit tests with `cargo test --release --lib native::graph -- --test-threads=1`. Select Vulkan with `--no-default-features --features vulkan` before the test arguments. Set `TILEINK_NATIVE_GPU` to the physical adapter ID when pinning the device. The integration tests request runtime validation when `TILEINK_TEST_VALIDATION` is set.

Windows DX12 and Vulkan were tested on the device above. The standard single-threaded Release suites passed 1,089 tests on DX12 and 1,099 on Vulkan. All 1,712 DX12 SVG fixtures matched the original local baseline byte for byte. A separate Vulkan run of all 1,712 matched its own baseline from before the queue and rounding fixes. Five of six existing DX12 screenshot examples were unchanged. The `shader_graph` example changed at 1,044 pixels and the new `model_viewer` changed at 2,969 pixels. Both changes followed explicit source-over rounding. The largest per-channel change was one. Human review accepted both outputs. Each updated screenshot matched byte for byte between DX12 and Vulkan. The [regression record](benchmarks/renderer-regression-windows-2026-12-13.json) includes the previous hashes and both sets of 15 accepted example hashes. The texture producer, model viewer, Canvas material, material studio and [scene scale](scene-scale.md) examples ran on both Windows backends.

To run the pinned DX12 runtime checks in one process, start with the tests that enable the debug layer. A process that already created a device without debugging cannot enable it later.

```sh
cargo test --release --lib -- --ignored --test-threads=1 native::renderer::gpu_tests::selection_paint native::runtime::
cargo test --release --lib native::renderer::gpu_tests -- --ignored --test-threads=1 --skip selection_paint
```

The focused DX12 tests also ran with the debug layer. The two commands above passed 148 and 56 tests respectively. The first group includes two `selection_paint` tests that also passed in isolation. The second group ran on both Windows backends without validation. The HLSL compiler suite passed eight tests on each backend with the pinned DXC toolchain. Vulkan reported `ERROR_LAYER_NOT_PRESENT`. The same two pixel comparisons passed in a temporary diagnostic run without validation. Their validation-enabled Vulkan runs are outstanding.

Linux passed a Vulkan cross-target compile and lint check without a native runtime. The Metal Rust library, new examples and integration tests were type-checked for the macOS ARM64 target with shader generation isolated. The Windows host lacks Xcode and Apple GPU hardware. Metal shader compilation, runtime behavior, performance and pixel comparisons remain unverified.
