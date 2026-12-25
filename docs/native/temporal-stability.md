# Temporal stability in Breakwater

> Historical results from before 3D lighting was removed. For the current rendering behavior and tests, see [surface materials](surface-materials.md).

## What changed

1. **Depth layers.** A draw can contain several walls. The motion resolve now detects discontinuities even when the draw ID is identical. It compares projected depth with a relative tolerance and a quantization floor. The GPU regression covers a newly exposed surface, an adjacent depth in the same draw and an unrelated third depth.
2. **Thin geometry.** A pair of RGBA8 textures retains coverage, luminance, signed change and confidence. At 1920×1080 this adds 15.82 MiB per TAA view before allocator rounding. The thin-geometry switch gates the filter. Disabling the filter now leaves two one-pixel bindings and releases the full-sized confidence maps. The state advances together with the submitted color history. A camera cut drops it.
3. **Flicker suppression.** Opposite-side contrast distinguishes narrow ridges from step edges. Alternating luminance can renew a short-lived lock at a supported feature. Rejected depth, a velocity break or loss of support prevents indefinite reuse. This heuristic can still miss geometry that falls between all samples.
4. **Shadow page scheduling.** The demand pass weights visible receivers by estimated projected texel size, capped at eight times the base weight. A page stays in the atlas while it fades back to the complete parent. Its successor then fades in. Each transition takes four submitted frames. Neighbours share the smaller weight at the edge. The hard page budget still applies, so after a large camera move the parent can remain visible while slots retire.
5. **Directional clipmaps.** With cascades enabled, a positive `shadow_quality.clipmap_radius` selects four nested, texel-aligned light projections. The finest half-width is a requested world-space radius, rounded to an octave of the light volume. The last level covers the whole volume. Zero keeps the existing view-depth cascades. The test requests 16 world units.
6. **Subpixel LOD.** Screen error can be directional for authored coverage proxies. CPU and GPU apply the bound to both camera and shadow views. The Breakwater exporter integrates narrow plank gaps into a triangular linear-color profile while preserving the outer extent. In the test, one 120-triangle deck becomes 66 triangles. This approximates the appearance of a gap. It cannot reproduce a view through the opening. The upright posts keep their original geometry.
7. **Shadow map ray tracing (SMRT).** `shadow_quality.smrt_rays` selects 1–16 stratified rays over the sun disk for opaque and ocean raster shadows. Zero keeps the existing filters. The test uses four rays at 0.00465 radians. Each ray examines at most 16 intervals out to a capped 23-texel offset. The receiver plane rejects self-intersections. A crossing test catches blockers that straddle sample intervals. Narrow contact shadows retain the quadratic filter. Single-layer depth, finite reach and low ray counts limit penumbra accuracy. No hardware ray tracing is required.

After the first review, a bright wall edge and several post tops still changed abruptly. The refined TAA checks both projected depths and accepts the second layer only when the velocities agree within 0.225 pixels per axis. At intersections it reconstructs a two-dimensional current footprint. For complete history footprints it reduces repeated bilinear blur using the local second difference, clamped to the range of accepted taps. This is a native-resolution method. It makes no claim of matching a particular commercial engine.

## Authoring a prefiltered mesh

The original rigid glTF primitive remains usable by ordinary readers. In its `extras`, provide up to eight levels in increasing order of positive, finite object-space error. Each entry references a mesh with one primitive, the same material and fewer triangle indices. Keep the substitute out of the active node tree. Omit `axis` for isotropic error. Specify the same X, Y or Z for every level only if the displacement bound holds along that mesh axis. The importer checks structure and ordering. The author is responsible for the error bound. Deformed draws and overridden vertex color sets do not use these proxies. A zero pixel budget selects the original mesh.

```json
{ "extras": { "tileinkLods": [{ "mesh": 12, "error": 0.02, "axis": "Z" }] } }
```

See [the exporter](https://github.com/Jianqoq/tileink/blob/0a055ce01454643c79a48ec3616212f798aa0d37/games/breakwater/tools/filtered.py), [asset validation](https://github.com/Jianqoq/tileink/blob/0a055ce01454643c79a48ec3616212f798aa0d37/bevy_tileink/src/asset/lods.rs), [projection](../../src/native/scene3d/visibility.rs) and temporal resolve.

## Paired measurements

Windows, GeForce RTX 4090, driver 610.88. Both backends render the same Breakwater game world offscreen at native 1920×1080 with TAA and raster shadows. Each launch loads the streaming cells, waits for the initial population, warms 20 frames and times 90 frames at a fixed camera. The separate motion capture holds W for 16 fixed 60 Hz updates. Readbacks, Studio UI and presentation are excluded from timed frames. These numbers describe rendering throughput. They do not predict interactive Studio frame rates.

The table gives medians of three isolated release runs in forward, reverse and forward order. Each GPU value is the median of per-frame queue timings. Peak MiB comes from the device memory counter including driver allocations. It varies in larger steps than texture storage. Compare the first eight rows per backend with their immediate predecessor. **Project defaults** compares the original project directly with the final version using its original cascade policy and SMRT disabled. Stages two and three use a temporary shader selector in their test executables. The page scheduler and later optional features share one binary, so the change at stage four also includes any cost of the disabled paths. All shipping variants use embedded shaders.

Static mean and maximum are absolute RGB channel differences on a 0–255 scale. The motion score is the mean absolute second difference of integer luminance over the moving sequence. The last column counts samples above 16 as a percentage. Real motion, animated water and changes in contrast also affect these scores. They cannot isolate flicker on their own.

| Change | Backend | FPS | GPU ms | Peak MiB | Static mean / max | Motion | >16 (%) |
|---|---|---:|---:|---:|---:|---:|---:|
| Depth layers | DX12 | 423.0 → 423.0 | 2.1996 → 2.1873 | 474.27 → 474.27 | 0.00118 / 6 | 6.1424 → 6.1480 | 11.8950 → 11.9227 |
| Depth layers | Vulkan | 433.0 → 430.3 | 2.2002 → 2.2007 | 466.52 → 466.52 | 0.00118 / 6 | 6.1422 → 6.1478 | 11.8946 → 11.9223 |
| Thin coverage | DX12 | 423.0 → 434.5 | 2.1873 → 2.1166 | 474.27 → 491.14 | 0.00079 / 2 | 6.1480 → 6.1449 | 11.9227 → 11.9183 |
| Thin coverage | Vulkan | 430.3 → 421.0 | 2.2007 → 2.2063 | 466.52 → 483.39 | 0.00079 / 2 | 6.1478 → 6.1447 | 11.9223 → 11.9180 |
| Flicker lock | DX12 | 434.5 → 432.5 | 2.1166 → 2.1750 | 491.14 → 491.14 | 0.00008 / 2 | 6.1449 → 6.1393 | 11.9183 → 11.9035 |
| Flicker lock | Vulkan | 421.0 → 430.3 | 2.2063 → 2.2038 | 483.39 → 483.39 | 0.00008 / 2 | 6.1447 → 6.1391 | 11.9180 → 11.9032 |
| Page scheduling | DX12 | 432.5 → 421.5 | 2.1750 → 2.2364 | 491.14 → 531.46 | 0.42956 / 105 | 6.1393 → 6.1391 | 11.9035 → 11.8990 |
| Page scheduling | Vulkan | 430.3 → 420.4 | 2.2038 → 2.2307 | 483.39 → 483.39 | 0.47410 / 105 | 6.1391 → 6.1391 | 11.9032 → 11.9022 |
| Clipmaps | DX12 | 421.5 → 429.5 | 2.2364 → 2.1596 | 531.46 → 531.46 | 0.06040 / 79 | 6.1391 → 6.1392 | 11.8990 → 11.8984 |
| Clipmaps | Vulkan | 420.4 → 443.5 | 2.2307 → 2.1464 | 483.39 → 483.39 | 0.41038 / 79 | 6.1391 → 6.1390 | 11.9022 → 11.8980 |
| Prefiltered slats | DX12 | 429.5 → 410.5 | 2.1596 → 2.1862 | 531.46 → 531.49 | 0.00340 / 51 | 6.1392 → 6.1381 | 11.8984 → 11.8962 |
| Prefiltered slats | Vulkan | 443.5 → 443.6 | 2.1464 → 2.1384 | 483.39 → 483.52 | 0.00340 / 51 | 6.1390 → 6.1379 | 11.8980 → 11.8958 |
| SMRT | DX12 | 410.5 → 377.8 | 2.1862 → 2.4300 | 531.49 → 531.49 | 0.00069 / 8 | 6.1381 → 6.1381 | 11.8962 → 11.8961 |
| SMRT | Vulkan | 443.6 → 398.7 | 2.1384 → 2.3526 | 483.52 → 483.52 | 0.00068 / 8 | 6.1379 → 6.1379 | 11.8958 → 11.8958 |
| TAA refinement | DX12 | 377.8 → 396.8 | 2.4300 → 2.3316 | 531.49 → 531.49 | 0.00186 / 9 | 6.1381 → 6.1093 | 11.8961 → 11.8621 |
| TAA refinement | Vulkan | 398.7 → 396.2 | 2.3526 → 2.3555 | 483.52 → 483.52 | 0.00186 / 9 | 6.1379 → 6.1091 | 11.8958 → 11.8618 |
| Project defaults | DX12 | 423.0 → 425.6 | 2.1996 → 2.1504 | 474.27 → 531.49 | 0.43232 / 105 | 6.1424 → 6.1089 | 11.8950 → 11.8625 |
| Project defaults | Vulkan | 433.0 → 426.7 | 2.2002 → 2.2262 | 466.52 → 483.52 | 0.43233 / 105 | 6.1422 → 6.1087 | 11.8946 → 11.8623 |

The default workload changed by +0.6% in DX12 throughput and −1.5% in Vulkan throughput. Such small differences are sensitive to scheduling. Peak device usage rose by 57.22 MiB on DX12 and 17.00 MiB on Vulkan. The DX12 step at page scheduling includes a change of executable and allocator state. The device counter alone cannot attribute those 40.32 MiB to page data. The optional four-ray shadows cost about 0.24 ms on DX12 and 0.21 ms on Vulkan in the paired run. They stay disabled by default.

## Local checks

Frame numbers are zero-based. For the bright edge behind the eaves, integrate red-channel coverage across x = 738–743, normalized between 173 and 237, for rows 243–288. The standard deviation of the per-row step removes common horizontal translation. The first column averages that statistic over 15 steps. The second isolates frames 11 and 12. This is an image-space estimate, not ground-truth geometry.

Post and board scores are mean absolute changes in red, respectively in x = 875–912, y = 317–359 and x = 905–1014, y = 345–359. The window measurement interpolates the 10% and 90% intensity crossings of the right pane edge over rows 246–274. The pane and frame determine the local contrast. A narrower transition at similar contrast indicates less blur on this edge.

| Version | Backend | Bright edge (px) | 11 → 12 (px) | Posts 1 → 2 | Window width (px) | Contrast | Board gap 12 → 13 |
|---|---|---:|---:|---:|---:|---:|---:|
| Baseline | DX12 | 0.403 | 0.455 | 4.473 | 1.957 | 185.086 | 2.099 |
| Baseline | Vulkan | 0.403 | 0.455 | 4.473 | 1.957 | 185.086 | 2.099 |
| Flicker lock | DX12 | 0.205 | 0.187 | 3.154 | 1.970 | 185.086 | 1.799 |
| Flicker lock | Vulkan | 0.205 | 0.187 | 3.154 | 1.970 | 185.086 | 1.799 |
| SMRT | DX12 | 0.202 | 0.189 | 3.025 | 1.971 | 185.000 | 0.781 |
| SMRT | Vulkan | 0.202 | 0.189 | 3.025 | 1.971 | 185.000 | 0.781 |
| TAA refinement | DX12 | 0.072 | 0.090 | 1.768 | 1.859 | 185.112 | 0.792 |
| TAA refinement | Vulkan | 0.072 | 0.090 | 1.768 | 1.859 | 185.112 | 0.792 |
| Project defaults | DX12 | 0.071 | 0.091 | 1.768 | 1.859 | 185.144 | 0.838 |
| Project defaults | Vulkan | 0.071 | 0.091 | 1.769 | 1.859 | 185.144 | 0.838 |

For a separate sharpness control, the same camera path with AA off measured a 0.818 px window transition and 0.404 px average bright-edge variation. TAA with 2×2 supersampling measured 1.514 px and 0.047 px, respectively. Native TAA measured 1.859 px and 0.071 px. All three output 1920×1080. Supersampling shades 3840×2160 internally. One additional run measured 7.56 ms GPU on DX12 and 7.86 ms on Vulkan with supersampling. These controls are illustrative single runs. They do not compare engines.

Compared with the intermediate LOD capture, the largest change in the post region between frames 1 and 2 fell from 83 to 44. The maximum at the bright wall between frames 11 and 12 fell from 44 to 15. The largest static channel difference between backends with the final project defaults was 64, with 110 pixels differing by three or more. The post tops, moving wave highlights and distant thin silhouettes can still vary between frames.

## Optional high-resolution temporal reconstruction

Select `AntiAliasing::Tsr` in the renderer or `Filter::Tsr` in Studio. The default remains TAA. Tileink shades the scene at the selected viewport resolution. It stores two RGBA8 histories at twice the width and height. Each output pixel updates four subpixel sites using sample distance, projected motion, valid coverage and a reactive mask. Unsupported reprojections, newly exposed surfaces and the separate water resolver cannot borrow stale detail.

The display filter compares the reconstructed signal to a cross of integrated, reprojected neighbours. A raw, jittered sharpening stencil produced an observable increase in flicker at the harbour wall. The output is bounded by its neighbourhood. A separate unsharpened native target prevents sharpening from feeding back into the next frame. A settled static pixel freezes its sites and its stencil after the jitter sequence. A rejected submission never rotates these histories.

With thin coverage enabled this accounts for 64 bytes per output pixel, compared with 28 for TAA. At 1920 × 1080 the difference is 71.19 MiB in logical attachments. Process memory also depends on driver allocation. Each dimension of the detail history must fit the device limit. The mode does not automatically lower shading resolution. The implementation is independent of Unreal Engine.
