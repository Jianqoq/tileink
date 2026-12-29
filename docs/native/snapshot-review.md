# Visual snapshot review

Start at `3f94121d` on the 3D branch. The [gallery](../../tests/transport_quality/README.md) uses unchanged 8192 SPP denoised Cycles PNGs. Compare all 67 scenes and 416 outputs, including separate LOD poses and alpha traversal. This review covers only 3D rendering. Figures below are local mean absolute differences in displayed 8-bit RGB channels. Inspect small patches too, since a small bright object has little effect on the mean. These are review aids, not acceptance thresholds or perceptual scores ([D76](research-credits.md)).

## Direct light through thin sheets

At a diffuse receiver behind glass the light connection terminated on a covered triangle even though camera transport allowed that same sheet to transmit. A point light has zero chance of being found by a random continuation. A separate off-axis source test now checks the unfiltered RGB ratios for zero, one and two sheets and an opaque blocker. The camera sees no glass in that check.

Apply coverage, tint and the two-interface Fresnel transmission at actual intersections for delta and direct-only sources. Leave solid refraction and paths already reachable by continuation to their own strategies, avoiding a second contribution. This is a straight-through sheet model, without an angular blur approximation for rough solids. See [D57, D59 and D77](research-credits.md). The implementation is independent.

| Scene | DX12 1 SPP | Vulkan 1 SPP | DX12 4 SPP | Vulkan 4 SPP |
| --- | ---: | ---: | ---: | ---: |
| pane | 72.84 → 0.47 | 72.84 → 0.47 | 72.85 → 0.40 | 72.85 → 0.40 |
| tint | 55.44 → 0.40 | 55.44 → 0.40 | 55.44 → 0.28 | 55.44 → 0.28 |
| blocked | 69.39 → 0.50 | 69.39 → 0.50 | 69.40 → 0.39 | 69.40 → 0.39 |
| layers | 69.11 → 1.17 | 69.11 → 1.17 | 69.10 → 0.42 | 69.10 → 0.42 |

The same release capture left paper, coated, stripes and slide byte-identical on both backends. The real blocker and its shadow remain visible. Hybrid has a separate path for the receiver behind a sheet.

## Hybrid receivers behind stacked sheets

The hybrid probe stopped on its second pane and its direct shadow filter accepted only the camera's first instance. An unfiltered test on the software traversal reported green minus red of 0.14380 on the bare receiver, 0.03047 behind one tinted pane and **zero** behind two. Trace the straight transmission chain up to the configured interface count. Carry the product of the filters, cone and remaining budget, and use the actual diffuse receiver for depth and normal guides. Test all intersected eligible sheets independently on the light segment. A solid, emitting or rough interface remains on the optical walker. See [D1, D59, D78](research-credits.md).

Hybrid RGB error for layers fell from 68.20 to 3.52 on each backend. The other nine controls (paper, pane, tint, blocked, coated, stripes, slide, vitrine_clear and vitrine_water) stayed byte-identical. Hardware and software checks exercised two sheets, the intervening opaque blocker and a compact mesh source. Two small false highlights from point lights remain visible on the clear sheet here.

## Point lights on smooth reflectors

The hybrid continuation chose the exact mirror direction while the direct estimator still evaluated a finite-width GGX peak from the numerical denominator guard. For point and zero-radius directional sources that peak produced resolved white spots on smooth glass. Reuse the existing smooth classification when evaluating direct lobes, including selection and secondary lighting. Leave diffuse illumination, finite emitters and rough reflections intact ([D79](research-credits.md)). A raw test includes a glossy control and a diffuse control.

Both backends passed four radiance tests and 19 hybrid scenes, including a separate alpha traversal for the reflected leaf. In pane the worst 24×24 luma-weighted absolute discrepancy went from 106 to 13. In mirror_object_start the number of pixels with any channel off by more than 64 went from 7,705 (DX12) and 7,709 (Vulkan) to zero. Inspecting water_entry_submerged confirmed that the spots were false even though removing them from an already underlit image increased its mean error by about 0.06. The animated skin still showed separate square blotches (about +0.016 mean error). Those and the lagging reflected object need separate investigation.
