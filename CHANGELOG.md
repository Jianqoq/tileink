# Changelog

## 0.2.0

- The renderer now uses the `NativeRenderer` API. Select DX12, Vulkan, or Metal
  with a Cargo feature. Applications migrating from 0.1.2 need to update their
  WGPU renderer setup and presentation code.
- Both Git and crates.io builds use the same COSMIC Text snapshot with the
  wrapped-text ellipsis fix. The registry dependency is `tileink-cosmic-text`.
  Use Tileink's text re-exports or the same snapshot when passing layout buffers
  between crates.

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
