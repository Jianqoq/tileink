---
title: NativeRenderer API
---

# NativeRenderer API

## Render graph and 3D viewport

On native devices, query `NativeContext::capabilities()` for resource limits, graphics and timestamp support. Call `set_gpu_timing(true)?` before constructing renderers. Each submission's `wait_with_gpu_time()?` reports an optional GPU duration. Untimed submissions and frames without GPU work return `None`. `FrameProfile` measures CPU time.

Declare resources and ordered passes with `RenderGraph::new`. Each output has one writer. Supply imported textures to `execute` in declaration order. The callback submits Graphics, Canvas and Compute work. The graph runs Copy and Composite. Composite takes the background first and the foreground second for premultiplied source-over. Use Persistent for a static UI and composite again whenever the background changes. Wait for every returned receipt. Writes submitted before a failure remain visible.

`scene3d::Mesh` holds vertex and index buffers. An `Instance` references a mesh and texture. `Renderer3D::render` uses a perspective camera, directional lighting and depth testing. A zero dimension pauses rendering. Run the `model_viewer` example for a rounded viewport or `canvas_material` to sample a Canvas on a mesh.

## Unlit color and scenery

`scene3d::pbr::Scene::render` combines base color, textures, vertex color and transparency. `Scenery` sets the optional sky and ocean. Toggling the background leaves opaque mesh colors unchanged. Run `cargo run --release --example material_studio` to check the base colors.

## Large scenes and resource budgets

`NativeTexture::upload_rgba8` accepts tightly packed premultiplied sRGB RGBA8 rows, top row first. Upload a static material once. A Canvas using `TextureContent::Tracked` sees subsequent writes accepted on the same queue.

`Scene3D` stores instances by host ID. Call `set` to insert or replace, `remove` to delete and `revision` to inspect the instance revision. Share the scene and geometry across views. Give each view its own `Renderer3D` and output texture.

- Start a `LodChain` with the original mesh. Each `push` requires fewer triangles and a larger object-space error bound relative to the original. All resources must share a device.
- `RenderSettings::max_error_pixels` sets a camera projection error bound. Zero keeps original geometry.
- `scene3d::attachment_bytes(size)` counts basic view color and depth attachments.
- `SceneFrame::wait()` waits for completion and returns visibility and attachment statistics.
- Query `NativeContext::memory_usage()` after submission for driver-reported usage and budget. It returns `None` when unavailable. Samples include other process allocations and can miss peaks between observations.

Run `cargo run --release --example scene_scale` to compare full and simplified geometry. Append `-- --gpu` for GPU timings or `-- --stress 16384` to exercise two views, resize, suspension, recovery and budget fallback.

## NativeRenderer

Construct with `NativeRenderer::new(NativeBackend::Dx12, width, height)` or `NativeRenderer::with_context(&context, width, height)`. Immediate methods include `render`, `render_with_text`, `render_to_image`, `render_to_texture`, and `render_to_target`. Retained equivalents begin with `render_retained`. Image methods return a submission whose `readback()` waits and produces an `Image`. GPU-only submissions return a receipt for explicit synchronization. `insert_image`, `remove_image`, and `clear_images` manage image resources. `set_clear_color` and `invalidate_retained_history` update renderer state.

Metal requires an Apple7 or newer Apple GPU, Tier 2 argument buffers, and at least 256 threads per compute threadgroup. Final drawing uses hardware TBDR render passes. Full-target fine passes dispatch tile shaders that read and write the on-chip imageblock. Clip-local and incremental draws rasterize only active tiles and fetch destination colors from the attachment. Analytic path coverage, clipping, text, and blending retain their shared semantics. Geometry preparation and neighborhood filters remain compute operations.

Metal also supports conservative clip-local tile selection. Non-text pure-clip plans reuse preallocated particle slots, avoiding repeated counting, prefix scans, and full-viewport drawing. Retained updates still account for damage from removal or reparenting; mixed group and text schedules retain regular allocation.

Metal compute dispatches, texture copies, and rendering retain separate encoder boundaries to preserve resource dependencies between clip emission and drawing.

Imported textures used as drawing targets require `ShaderRead | ShaderWrite | RenderTarget` usage. Sparse updates, background blending, and targets larger than the viewport load existing contents to preserve untouched pixels. Full target replacement can discard old colors.

Filter recording propagates the original error, including missing or forward graph references. Allocation or native shader recording failures abort the frame and release acquired scratch surfaces while preserving the first error. Native frames record directly into their caller-owned batch; output and synchronization APIs own target copies and submission.

Vulkan pipeline and driver-cache creation errors propagate without a cache-miss retry. Vulkan handles incompatible driver data; cache export or publication failures release the native objects created by that invocation.

DX12 debug enablement and device creation share a process-wide lock. If a panic during creation poisons that lock, later debug enablement or device creation returns an initialization error before calling D3D12, preventing reuse of interrupted creation state.
