# Third-party notices

Tileink's original code is available under the [MIT License](LICENSE-MIT) or
[Apache License 2.0](LICENSE-APACHE). Third-party portions retain the terms below.

## Text rendering

- The correcting coverage functions in the HLSL and Metal text shaders adapt the
  complementary-background contrast correction and inverse blend from Skia
  ([SkMaskGamma.cpp](https://skia.googlesource.com/skia/+/d2b9e48baf1697760afc1dc8ea3ad40110b8cacc/src/core/SkMaskGamma.cpp),
  Copyright 2012 Google Inc.). Tileink evaluates the transfer per sample. The
  [Skia BSD-3-Clause notice](licenses/Skia-BSD-3-Clause.txt) accompanies the shaders.
- The UI baseline placement follows the behavior of Chromium Blink's
  [font metric rounding](https://chromium.googlesource.com/chromium/src/+/main/third_party/blink/renderer/platform/fonts/font_metrics.cc)
  and [half-leading calculation](https://chromium.googlesource.com/chromium/src/+/main/third_party/blink/renderer/core/layout/inline/line_utils.cc).
  The portable LCD mask path uses the sample offsets specified in
  [FreeType's Harmony LCD documentation](https://freetype.org/freetype2/docs/reference/ft2-lcd_rendering.html).
- Windows font masks use the system [DirectWrite API](https://learn.microsoft.com/en-us/windows/win32/directwrite/direct-write-portal).
- The [COSMIC Text snapshot](https://github.com/pop-os/cosmic-text/tree/f9a7e68750a19b0128723791143f7851954b8fa8)
  is Copyright System76 and contributors, under MIT or Apache-2.0. The Git
  checkout has the snapshot and the original licenses under
  `third_party/cosmic-text/`. The packaged dependency `tileink-cosmic-text`
  carries those licenses in its own archive.

## Rendering effects and design references

- The HLSL and Metal liquid glass shaders adapt refraction, dispersion,
  Fresnel highlights, and glare from
  [Liquid Glass Studio](https://github.com/iyinchao/liquid-glass-studio/blob/a467dc3cf3d55c7f70523c3a42409eb7278f616d/src/shaders/fragment-main.glsl),
  Copyright 2024 Charles Yin, [MIT](licenses/Liquid-Glass-Studio-MIT.txt).
  The sRGB and LCH conversions retain the attribution to
  [GLSL Color Functions](https://github.com/Rachmanin0xFF/GLSL-Color-Functions),
  Copyright 2022 Adam Lastowka, [MIT](licenses/GLSL-Color-Functions-MIT.txt).
  [Inigo Quilez's signed distance functions](https://iquilezles.org/articles/distfunctions2d/)
  are a reference for rounded-box distance.
- SVG turbulence adapts the lattice setup and noise algorithm from the
  [W3C SVG 1.1 feTurbulence reference](https://www.w3.org/TR/SVG11/filters.html#feTurbulenceElement).
  Tileink prepares the gradient tables in Rust and evaluates noise on the GPU
  with explicit handling for stitched lattice coordinates.
  [W3C Software Notice and License](licenses/W3C-SVG-Turbulence.txt).
- Tileink's compute rendering architecture draws inspiration from
  [Vello](https://github.com/linebender/vello) and its underlying research.

## Repository assets

The Cargo library package excludes these SVG fixtures, fonts, and examples.

- Fixtures and resources imported from the
  [resvg test suite](https://github.com/linebender/resvg-test-suite/tree/d8e064337faf01bc5a9579187a56dbdbe3eacc72)
  retain its MIT notice in `src/svg/LICENSE-resvg-test-suite-MIT.txt`.
  Specific artwork and fonts retain their own terms.
- The **W3C SVG Logo** appears in the SVG fixture resources and their derivatives,
  including raster and compressed variants, embedded test images, and reference
  renders. The fixtures use resized, reformatted, or re-encoded artwork under
  [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/).
  [W3C SVG logo and usage policy](https://www.w3.org/2009/08/svg-logos).
- Test font sources, licenses, and subset changes are listed in
  `src/svg/fonts/README.md`.
- The independent Ghostscript Tiger example in `examples/tiger.svg` is
  [Ghostscript authors' artwork](https://commons.wikimedia.org/wiki/File:Ghostscript_Tiger.svg)
  under AGPL-3.0-or-later. The SVG matches the linked editable SVG apart from
  checkout line endings. `examples/LICENSE-Ghostscript-Tiger-AGPL-3.0.txt`
  contains the license. The original
  [Ghostscript EPS](https://github.com/ArtifexSoftware/ghostpdl/blob/master/examples/tiger.eps)
  is also available upstream.
