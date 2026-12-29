# Hybrid rebuild · first complete image sweep

## Scope

This is a preservation point on `codex/hybrid-rebuild`. The empty boundary is `ba9c9a6e`. The comparison images come from `5f6dc376`. The reason to repeat the 3D sweep was a complete replacement of the hybrid stages and an explicit request for all the images before corrections. The earlier [receiver and shadow checks](../snapshot-review.md), [lighting trials](hybrid-direct-light.md) and [optical trials](bistro-hybrid-transport.md) describe the old pipeline. For the new data flow and research attribution see [the design](../hybrid-rebuild.md) and [H1–H20](../research-credits.md).

The 68 in-tree scenes use their recorded cameras, materials, light lists, animation and LOD sequences. No Cycles, path-traced, standalone atmosphere or 2D reference changed. A single release-mode Rust capture test drives each group. Runs were batched by scene list. The scene list and comparison PNGs are in [transport_quality](../../../tests/transport_quality/README.md).

- RTX 4090, driver 621.47, DX12 and Vulkan, 1920 × 1080, hardware queries, native DLAA, up to six optical events. The capture asks for NRD and passes its fixed 16 ms frame interval. A missing signal can disable an individual filter.
- Default four candidate draws per eligible primary receiver, up to four neighbors and eight current-frame equivalents from earlier proposals. One selected stochastic visibility connection, separate explicit light connections when applicable. A blocked connection can also query the blocker distance. The hierarchy launches one direction per eligible pixel, four distance levels and 32 base direction bins. Secondary lighting and optical continuations can add queries. These counts do not describe full path samples.
- The first DX12 run used system SDK 616. Five opacity cases were repeated under Agility 620 to test hardware micromaps. Those images replace the fallback captures. Both APIs reported 32 mapped triangles per case. The additional alpha comparisons are included in the totals.
- Release shader compilation checks for both targets passed. Initial launch and binding diagnostics used reloadable copies of the same shader text. The committed renderer embeds the text in the executable. This was a correctness sweep, with no performance comparison.

## Observations

For each output take the mean absolute difference across the displayed 8-bit RGB channels against its existing denoised 8192 SPP Cycles image. Then average the 75 outputs per API with equal weight. This is descriptive and does not change the snapshot tests or create a new tolerance.

| API | Integrated images | First rebuild | Images |
| --- | ---: | ---: | ---: |
| DX12 | 1.081 | 4.249 | 75 |
| Vulkan | 1.081 | 4.266 | 75 |

All 150 hybrid PNGs were produced and inspected. The 68 Cycles references were held fixed. The two additional LOD frames and five alpha controls per backend account for the difference between the group and scene counts. The hashes of all new captures and Cycles files match the local review set [H19].

This revision fails visual acceptance. Examples include missing in-scattering in fog, dark receivers behind glass, unstable indirect highlights and a stepped terminator on smooth geometry. The DX12 transport checks also reveal unresolved failures including compact light shadows, camera-inside-medium transport, reflected motion and screen-hit fallback. Test expectations have been kept. Preserve the branch for comparison. It is not ready to replace the integrated renderer.
