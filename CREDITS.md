# Tileink research and credits

Thanks to the researchers, standards editors and maintainers whose work informs Tileink. These entries distinguish documented precedents, implementation dependencies and references checked during review. A comparison does not establish that code was copied. The linked source files and reports describe what Tileink actually does.

- [2D drawing, SVG and text](#2d-drawing-svg-and-text)
- [Shared backends and measurement](#shared-backend-and-measurement-references)
- [SVG regression fixtures](#svg-regression-fixtures) and [font credits](src/svg/fonts/README.md)
- [3D rendering and shared reconstruction](#3d-rendering-and-shared-reconstruction)
- [3D bibliography and design decisions](docs/native/research-credits.md)
- [Hybrid lighting noise and NRD REBLUR signal integration](docs/native/experiments/lumenfold-hybrid-noise.md)

## 2D drawing, SVG and text

### Rasterization, color and filters

| ID | Authors and primary source | Connection to Tileink |
| --- | --- | --- |
| V1 | The Vello Authors, Linebender. [Vello architecture](https://github.com/linebender/vello/blob/main/ARCHITECTURE.md) and [path_count.wgsl](https://github.com/linebender/vello/blob/302fa902ebc5a7605b6664393d43abaf369eee29/vello_shaders/shader/path_count.wgsl), copyright 2023, checked in vello_shaders 0.8.0. | [Scan-line clipping](src/shared/scan_line.rs) explicitly names Vello's treatment of a segment touching only an upper tile boundary. The pinned version identifies the comparison source. The original revision consulted is unknown. |
| V2 | W3C CSS Working Group, Elika J. Etemad and Brad Kemper, [CSS Backgrounds and Borders Level 3, overlapping curves](https://www.w3.org/TR/css-backgrounds-3/#corner-overlap), 2024 draft. | [Corner geometry](docs/native/css-corner-geometry.md) uses one scale for overlapping adjacent radii. |
| V3 | W3C SVG Working Group, [SVG 1.1, second edition](https://www.w3.org/TR/SVG11/), 2011, and [SVG 2, painting](https://www.w3.org/TR/SVG2/painting.html), 2026 snapshot. | Compare fill, stroke, dashes, joins and caps in [SVG painting](src/svg/paint.rs). These are references for individual semantics, not a claim of complete SVG 2 support. |
| V4 | Thomas Porter and Tom Duff, [Compositing Digital Images](https://keithp.com/~keithp/porterduff/p253-porter.pdf), SIGGRAPH 1984. W3C CSS Working Group, editor Chris Harrelson and former editors Rik Cabanier and Nikos Andronikos, [Compositing and Blending Level 1](https://www.w3.org/TR/compositing-1/#porterduffcompositingoperators), 2024 draft. | Premultiplied color and the additive lighter operation in [SVG filters](src/svg/filter/primitives.rs). The [shared shaders](src/shaders/hlsl/shared/blend/) use W3C [color-dodge](https://www.w3.org/TR/compositing-1/#blendingcolordodge), [color-burn](https://www.w3.org/TR/compositing-1/#blendingcolorburn) and [non-separable blends](https://www.w3.org/TR/compositing-1/#blendingnonseparable), including the order of endpoint tests. |
| V5 | W3C SVG Working Group, [SVG 1.1 filter effects](https://www.w3.org/TR/SVG11/filters.html), 2011. W3C Filter Effects Task Force, [Filter Effects Module Level 1](https://www.w3.org/TR/filter-effects-1/), 2018 draft. | [Filter inputs and regions](src/svg/filter/) and [layer filters](src/shared/layer/filter.rs). |
| V6 | Ken Perlin, [An Image Synthesizer](https://www.cs.jhu.edu/~misha/Spring25/Readings/Perlin85.pdf), SIGGRAPH 1985. Stephen K. Park and Keith W. Miller, [Random Number Generators: Good Ones Are Hard to Find](https://www.firstpr.com.au/dsp/rand31/p1192-park.pdf), 1988. | Background for gradient noise and the random sequence. The [turbulence test](tests/support/turbulence_reference.rs) explicitly follows the [SVG feTurbulence definition](https://www.w3.org/TR/SVG11/filters.html#feTurbulenceElement). |

### Text and layout

| ID | Authors and primary source | Connection to Tileink |
| --- | --- | --- |
| T1 | The FreeType Project, [Subpixel Rendering and Harmony LCD geometry](https://freetype.org/freetype2/docs/reference/ft2-lcd_rendering.html), FreeType 2.14.3 reference. | [Glyph rasterization](src/text/raster.rs) uses the RGB or BGR geometry at offsets of 21/64 pixel. The [LCD coverage report](docs/native/ui-text-metrics.md) explains why another smoothing pass would spread the edges. Swash renders the masks. |
| T2 | Unicode Consortium, Josh Hadley, [Unicode Standard Annex #29, Unicode Text Segmentation](https://www.unicode.org/reports/tr29/tr29-49.html), revision 49, Unicode 18.0. | [Text hit testing](src/text/hit.rs) uses extended grapheme boundaries from unicode-segmentation when a cluster spans several graphemes. |
| T3 | zignis and COSMIC Text maintainers, [PR #535](https://github.com/pop-os/cosmic-text/pull/535), 2026, including the [5ea7aae revision](https://github.com/pop-os/cosmic-text/commit/5ea7aae78611652a6c88ba84d8ef3e3099fb32cf) | The [historical ellipsis check](docs/native/ui-text-metrics.md) covers wrapped whitespace. B3 identifies the current dependency. |

### Libraries used in the 2D implementation

Versions refer to the [workspace lockfile](Cargo.lock) at the 2026-12-28 review. Use the corresponding upstream projects for current authors, licenses and other contributors.

| ID | Project and contributors | Use |
| --- | --- | --- |
| B1 | Linebender contributors, [Peniko 0.6.1](https://github.com/linebender/peniko) and [Kurbo 0.13.2](https://github.com/linebender/kurbo) | Brushes, fills, paths, stroke expansion and affine transforms in the canvas and [pixel grid](src/pixel_grid.rs). |
| B2 | resvg and tiny-skia contributors, including Yevhenii Reizner and Linebender. [usvg 0.51.0](https://docs.rs/usvg/0.51.0/usvg/) in [resvg](https://github.com/linebender/resvg) and [tiny-skia-path 0.12.0](https://github.com/linebender/tiny-skia) | [SVG tree input](src/svg.rs) and the dashed, clipped-miter and zero-length stroke cases in [paint.rs](src/svg/paint.rs). |
| B3 | System76 and the COSMIC Text contributors, [cosmic-text 0.19.0 at f9a7e68](https://github.com/pop-os/cosmic-text/tree/f9a7e68750a19b0128723791143f7851954b8fa8), and Swash contributors, [Swash 0.2.11](https://github.com/dfrg/swash) | Shaped text, font selection, layout runs and [glyph masks](src/text/raster.rs). |
| B4 | The unicode-rs contributors, [unicode-segmentation 1.14.0](https://github.com/unicode-rs/unicode-segmentation) | Unicode segmentation in T2. |

### SVG regression fixtures

The [resvg authors](https://github.com/linebender/resvg/blob/fd5eab930042a85a342d25373c96eefbb44a9831/README.md) and the [Linebender contributors](https://github.com/linebender/resvg/tree/fd5eab930042a85a342d25373c96eefbb44a9831/crates/resvg/tests) provided the SVG corpus and regression renderings. At Tileink revision `3204b28e`, all 1,712 SVG files and 1,713 upstream PNG files in [tests](src/svg/tests/), all 10 [resources](src/svg/resources/) and the 21 font files match Git blobs in resvg 0.47.0 at `fd5eab930042`. This identifies matching content. The exact original download is unknown. The [upstream notes](https://github.com/linebender/resvg/blob/fd5eab930042a85a342d25373c96eefbb44a9831/crates/resvg/tests/README.md) explain how resvg generates its comparison images. Keep the separate `*.native.png` outputs distinct from those images.

- The resvg [workspace](https://github.com/linebender/resvg/blob/fd5eab930042a85a342d25373c96eefbb44a9831/Cargo.toml) and [crate](https://github.com/linebender/resvg/blob/fd5eab930042a85a342d25373c96eefbb44a9831/crates/resvg/Cargo.toml) offer an MIT option. Preserve the [Resvg Authors' MIT notice](src/svg/resvg-LICENSE-MIT.txt) from [the crate](https://github.com/linebender/resvg/blob/fd5eab930042a85a342d25373c96eefbb44a9831/crates/resvg/LICENSE-MIT).
- Thanks also to Reizner Evgeniy and contributors to the [original resvg test suite](https://github.com/linebender/resvg-test-suite/tree/d8e064337faf01bc5a9579187a56dbdbe3eacc72). Its [MIT notice](src/svg/resvg-test-suite-LICENSE-MIT.txt) is preserved from [the original suite](https://github.com/linebender/resvg-test-suite/blob/d8e064337faf01bc5a9579187a56dbdbe3eacc72/LICENSE).
- The [font credits and individual notices](src/svg/fonts/README.md) cover the font files separately. The test images and fonts stay outside the crate package.

### Shared backend and measurement references

These are the specific contracts cited by the linked 2D or shared reports. Links to living specifications identify the documents checked in the December 2026 review. They do not identify the revision originally read.

| ID | Authors and primary source | Connection to Tileink |
| --- | --- | --- |
| C1 | Microsoft and the DirectX Shader Compiler contributors. [HLSL to SPIR-V mapping, v1.8.2502](https://github.com/microsoft/DirectXShaderCompiler/blob/v1.8.2502/docs/SPIR-V.rst) and [current mapping](https://github.com/microsoft/DirectXShaderCompiler/blob/main/docs/SPIR-V.rst) | [Repeating 2D patterns](docs/native/m4-fine-patterns.md) at negative coordinates and the [earlier DXC checks](docs/native/cleanup-2026-10.md). |
| C2 | Apple, [Metal compute encoder setBytes](https://developer.apple.com/documentation/metal/mtlcomputecommandencoder/setbytes%28_%3Alength%3Aindex%3A%29). Microsoft, [Direct3D 12 resource barriers](https://learn.microsoft.com/en-us/windows/win32/direct3d12/using-resource-barriers-to-synchronize-resource-states-in-direct3d-12) | [Metal uploads](docs/native/metal-tbdr.md) and [DX12 staging](docs/native/dx12-staging-upload.md) check the immediate-data boundary and state decay respectively. |
| C3 | Intel and PresentMon contributors, [PresentMon console metrics](https://github.com/GameTechDev/PresentMon/blob/main/README-ConsoleApplication.md) | [2D clipping measurements](docs/native/clip-tile-selection.md) use displayed-frame intervals. A display interval and the renderer's GPU time measure different things. |
| C4 | Khronos Vulkan Working Group, [VkPipelineCacheCreateInfo](https://docs.vulkan.org/refpages/latest/refpages/source/VkPipelineCacheCreateInfo.html) and [VkDebugUtilsMessengerCallbackDataEXT](https://docs.vulkan.org/refpages/latest/refpages/source/VkDebugUtilsMessengerCallbackDataEXT.html). Microsoft, [AdjustWindowRectEx](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-adjustwindowrectex) | [Native runtime checks](docs/native/cleanup-2026-10.md) for incompatible pipeline caches, absent diagnostics and window sizing. |
| C5 | JSON-RPC Working Group, [JSON-RPC 2.0](https://www.jsonrpc.org/specification), 2013 update. Microsoft and the LSP contributors, [Language Server Protocol 3.17](https://microsoft.github.io/language-server-protocol/specifications/lsp/3.17/specification/#workspace_configuration) and [configuration request](https://raw.githubusercontent.com/microsoft/language-server-protocol/gh-pages/_specifications/lsp/3.17/workspace/configuration.md) | [Tooling review](docs/native/cleanup-2026-10.md) of method-not-found handling and client capability declarations. |
| C6 | Khronos Vulkan Working Group, [Ray traversal and opacity micromaps](https://docs.vulkan.org/spec/latest/chapters/raytraversal.html). Microsoft, [BC7 mode reference](https://learn.microsoft.com/en-us/windows/win32/direct3d11/bc7-format-mode-reference), 2021 | [Microtriangle indexing](src/native/runtime/ray/opacity.rs) and [conservative BC7 alpha bounds](src/native/runtime/ray/opacity/bc7.rs) in the ray tracing backend. |

## 3D rendering and shared reconstruction

The [Earth sky model](src/native/scene3d/sampling/scene/environment/daylight.rs) adapts [Blender 5.3.1 sky integration](https://github.com/blender/blender/blob/6dba84d904e6/intern/sky/source/sky_multiple_scattering.cpp) by Fernando García Liñán and Blender Authors. See the [MIT notice](src/native/scene3d/sampling/scene/environment/sky-LICENSE-MIT.txt) and D96 below.

The [dispersion calibration](docs/native/spectral-calibration.md) uses CIE 1931 standard observer and D65 measurements (CIE, 2019, [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/)). Only calculated channel moments are used. The source data are not bundled.

See the [3D research credits](docs/native/research-credits.md) for the full author lists, primary sources, scope of use, and comparisons that did not ship. The [experiment index](docs/native/experiments/README.md) separates Tileink measurements from research results. The same attribution rules apply to shared 2D and 3D code.

| Subject | Source pointers in the 3D bibliography |
| --- | --- |
| Mirrors, glass and motion decomposition | M1–M5 |
| Denoising, thin shadows and reconstruction | D1–D60 |
| [Snapshot scenes, Cycles references, local PNG gallery and Git filters](tests/transport_quality/README.md) | D1, D59–D75 |
| [Bistro snapshot cost and descriptor limits](docs/native/experiments/bistro-snapshot-cost.md) | D111a, D111b, D114–D114d |
| [3D visual review](docs/native/snapshot-review.md) | M1, M5, S3, S5, H1, H3, G1, G2, A7, A18, L6, D1, D2, D5, D27, D35, D57, D59, D76–D117 |
| BRDFs, sampling and path weights | S1–S5 |
| Direct lighting and resampling | L1–L6 |
| Indirect illumination, screen tracing, occlusion and backend selection | H1–H5 |
| Shared lighting at secondary hits and sampling multiple lobes | G1–G3 |
| Earlier experiments, including antialiasing, atmospheric and surface transport, path reuse, and GPU execution | [A1–A26](docs/native/research-credits.md#旧实验和技术报告的文献索引) |
| Receiver-local light sampling for hybrid reflections | [Bistro receiver experiment](docs/native/experiments/bistro-hybrid-receiver-lighting.md#研究与署名) |
| Indirect path reuse behind glass | [Rear receiver experiments](docs/native/experiments/rear-transmission-gi-reuse.md#资料与实现边界) |
| Material reconstruction through near-clear glass | [Refraction guide experiments](docs/native/experiments/falcor-hybrid-dx12-audit.md#折射底色引导与纹理颗粒) |
| Rough-glass GPU profiling and binary visibility | [GPU timer and DXR references](docs/native/experiments/rough-glass-path-profile.md#来源与范围), [secondary shadow measurements](docs/native/experiments/rough-glass-path-profile.md#复查灯桥镇次级阴影与命中解码), and [DXR masking and point cutouts](docs/native/experiments/rough-glass-path-profile.md#用实例掩码隔开阴影端点) |
| DX12 hybrid pipeline comparison and ambient occlusion | [Falcor stage comparison and GTAO](docs/native/experiments/falcor-hybrid-dx12-audit.md), and [conservative directional shadow coverage](docs/native/experiments/rough-glass-path-profile.md#方向灯光平面上的保守遮挡格) |
| DXR mesh organization and secondary hit shading | [Scene-level BLAS organization](docs/native/experiments/rough-glass-path-profile.md#tileink-dx12-场景级-blas-组织) and [secondary hit experiments](docs/native/experiments/rough-glass-path-profile.md#场景级-blas-后的次级着色与选灯查找) |
| Path tracing with exclusively mesh emitters | [Triangle emitter evaluation](docs/native/experiments/bistro-nee-at.md#纯三角形发光体的候选求值) |

## Maintaining this record

The resvg reference PNGs and matching Tileink outputs are stored with their SVG fixtures. [Snapshot layout and local gallery](tests/transport_quality/README.md).

Before deciding on a technical change, check the original work online and review existing results. Add the authors or maintainers, title, publication year or revision, stable link and the specific idea consulted. Point back from the implementation or experiment, even for rejected approaches. If the original source or version cannot be recovered, record the gap. Distinguish later verification from the original influence. For reused code and assets, preserve the upstream license, notices and modification history separately.
