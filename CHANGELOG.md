# Changelog

## Unreleased

- Added [on-demand geometry streaming](docs/native/live-rays.md#按需加载刚体网格) and sparse rigid mesh replacement for resident DX12 and Vulkan ray scenes. Optional prefetch uses retired CPU and GPU timings. Required geometry remains at full resolution.
- Validate output bounds and feedback before materializing a retained scene. A rejected request preserves an unchanged scene. Pending edits on the active scene force a redraw before scroll reuse resumes.
- Explicitly round source-over to the RGBA8 grid before storing the result. This removes one-byte conversion differences between the built-in filter, the shader graph example and the graph compositor.
- Fixed Vulkan queue selection on devices listing a compute-only family before a combined graphics and compute family. Host-imported queues keep their original family.
- Added `Scene3D` and `LodChain` for shared geometry across views, conservative visibility and explicit pixel error bounds. Adjacent draws reuse compatible texture and mesh bindings while preserving instance order.
- Added per-view attachment budgets, optional driver memory samples and direct static RGBA8 asset uploads. The [scene scale example](docs/native/scene-scale.md) compares coverage and measures a repeated two-view resize workload.
- Removed the 3D lighting system, including scene lights, shadows, ray tracing, radiance caches, denoisers and Studio controls. Meshes now use base color, textures and alpha. Water, sky, fog and upscaling operate independently. See [surface materials](docs/native/surface-materials.md) for the new rendering contract.
- Canvas image keys can sample same-context premultiplied RGBA8 textures. Accepted GPU writes invalidate every visible reference and dependent filters. External writers can publish a version or request conservative redraw.
- Added a single-queue render graph, source-over composition, optional GPU timings and an indexed 3D viewport. The model viewer and Canvas material examples exercise both directions of texture exchange.
- Fixed a retained blur group losing its contents after translation. The cached plan now includes the geometry-derived sampling bounds and patches them after synchronizing the new draw records.
- Reduced retained scene scan time for thin geometry. Draws smaller than a tile in either dimension cannot fully occlude one, so they skip the detailed opacity proof. See the [chart measurements](docs/native/texture-exchange.md#windows-chart-results).

- Preserve the closing join of SVG strokes with zero-length gaps and butt
  caps. CSS saturation values above 100% retain their full strength.

- Updated the Rust toolchain, renderer dependencies and documentation site.
  SVG trees now use usvg 0.51 with explicit resolvers. Filter inputs retain
  their document indices and implicit primitive regions inherit input bounds.
  This can clip blur, offset and dilation after a smaller primitive. Use an
  explicit subregion when the effect should extend beyond those bounds.
  Invalid convolution kernels yield transparent black and negative turbulence
  frequencies reset the pair before native command recording.

- Prepared text rows can supply an independent line height and baseline offset. Mixed inline leading needs both values, while visibility still uses the shaped glyph extents and the caller keeps the original glyphs and decorations.
- CPU tile memberships and GPU draw references use compact contiguous arenas with local dirty-range uploads. Retained geometry scan/cumsum reuses accepted unchanged paths and dispatches complete changed paths, rebuilding after version gaps, abandoned batches or output-buffer growth.
- Retained version gaps refresh draw/paint/text/layer uploads and derived spatial metadata together, fixing stale colors, placements and geometry after a materialized frame was skipped.
- Incrementally inserted retained subtrees preserve every draw batch and filter input, including sources outside the canvas. Filter localization now reads current retained order and membership instead of stale compilation tables.
- Retained filter, backdrop and mask subtrees preserve ancestor clips when nested layers are inserted or removed. Offscreen compositing now evaluates only its ancestor clips, removing unused fixed-depth group handling from Metal and HLSL.
- SVG `feComposite` and `feConvolveMatrix` now honor each primitive's filter color space. Convolution processes premultiplied colors by default and applies bias using the unclamped result alpha, matching the reference output.
- SVG pattern brushes now account for the path and viewBox transforms when sampling pattern tiles, fixing their scale and phase in native renders.
- Improved progressive blur shallow-edge quality with direct small Gaussian kernels, denser full-resolution levels, and delayed downsampling. Added independent `Balanced` (default) and `High` quality policies, edge/motion regression tests, and quality-specific benchmarks.

- Added GPU progressive blur for content and backdrop layers, with smooth directional strength, a calibrated multiscale pyramid, and retained-cache integration. Includes DX12/Vulkan HLSL, Metal shaders, semantic/GPU tests, a visual example, and Criterion benchmarks.

- SVG `feBlend` and `feComponentTransfer` now honor each primitive's `color-interpolation-filters` setting. The renderer previously dropped the setting and processed default linearRGB filters in sRGB; it now converts their premultiplied inputs and outputs at the primitive boundary while preserving explicit sRGB filters.
- Native DX12, Vulkan, and Metal renderer paths use shared scene semantics and backend-specific GPU resources.
- Immediate and retained rendering support renderer-owned images, host textures, and host presentation targets.
- SVG fixture rendering and release-mode test runners use the selected native backend.

## 0.1.2

- Added transactional retained scenes, incremental materialization, text preparation, and SVG lowering.
