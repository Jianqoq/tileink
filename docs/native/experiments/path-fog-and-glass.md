# Clear glass grid and path cost

Fog is covered by [the separate fog report](path-fog.md) and commit 61973a32e. The baseline here is that commit. The clear-glass quality baseline adds the Fresnel correction from the preceding comparison. Before profiling, consult the previous [glass sampling and reconstruction experiments](bistro-dolly.md) and [visibility cost report](bistro-snapshot-cost.md).

The old Path code samples the first two smooth interfaces through fixed 2 × 2 groups with a usually 50% reflection proposal. Changing the spatial grouping alone reduced the 1 SPP DX12 grid amplitude from 0.392 to 0.345. Sampling by physical Fresnel reflectance in per-pixel temporal strata reduced it to 0.019. Use it on ideal solid interfaces reached from an exterior camera. Earlier trials with wider scope raised the error in the `pane` and `water_total_internal` controls. The narrowed change preserved both controls byte for byte.

## Attributing the cost

RTX 4090 and driver 621.47. Native 1920 × 1080, full lighting pixels, six bounces, the existing path roulette and one RR F evaluation. Same static cabinet pose and frozen Cycles 8192 SPP denoised reference. DX12 loaded Agility 620. Standard DXC 1.8.2502.8 and the continuation override 1.9.2609.5 matched across variants. Capture 31 frames and exclude the first ten. Pass markers and separate whole-frame timestamp runs have different instrumentation.

| API, 1 SPP | Sum of path passes | RR pass | Whole GPU median | Whole GPU P95 |
| --- | ---: | ---: | ---: | ---: |
| DX12 | 5.50 → 8.01 ms | 2.05 → 2.07 ms | 7.98 → 10.21 ms | 9.05 → 11.14 ms |
| Vulkan | 4.01 → 5.77 ms | 2.05 → 2.06 ms | 6.56 → 8.93 ms | 7.20 → 9.54 ms |

The mean of instrumented DX12 frames 20, 25 and 30 has 5.181 million completed-path segment counts in the original and 7.705 million with the grid fix, an increase of about 49%. Zero-segment pixels and their tested camera pose are identical. Counts come from the terminal path segment ordinal, including misses after a hit. They do not count separate visibility queries or guide rays. The new Fresnel probabilities send more paths through both interfaces to the receivers and their subsequent shading. RR time barely changes.

## Avoiding zero work

A pure smooth solid dielectric has discrete reflection and transmission. Its continuous direct-light response is identically zero. The single-solid route did not share the existing simple-material early-out and still evaluated light proposals and could query visibility at those vertices. Skip the direct draw after proving that only the ideal solid dielectric remains. Leave the path event, emitter hit, roulette, guide and feedback logic in place.

Skipping zero direct work measured 9.31 ms on DX12 and 7.77 ms on Vulkan in the first 1 SPP probe, saving 0.91 and 1.16 ms relative to the corrected glass. Both PNGs matched the corrected-glass baseline byte for byte.

A second trial recovered the transmission response from the probability mass the sampler had already evaluated. Its medians were 9.47 and 7.75 ms, and the two PNGs were exact matches. The DX12 regression and the small Vulkan change did not justify keeping that response override.

The next trial reused a single Fresnel evaluation for both the event decision and the physical PDF. The smooth-only branch keeps the generic sampler's reflection and refraction directions and hemisphere checks. It bypasses the continuous lobe sampler only for a solid interface with no remaining lobes and a physical Fresnel proposal. Thin sheets, rough glass and modified proposals still use the generic sampler. This version measured 8.80 ms DX12 and 7.72 ms Vulkan in the first 1 SPP replay. The corrected-glass PNGs were still byte-identical.

An additional trial avoided evaluating the opaque material proposal's Fresnel term when the opaque weight was zero. It measured 8.81 and 7.75 ms and still matched the two PNGs. This change is omitted because the observed medians offered no additional savings over the dedicated sampler.

## Matched confirmation

Run all three binaries again as single-scene tests with the same pose, frames and SDK settings. Each P95 below is calculated over 21 measured GPU frames.

| API, 1 SPP | Original median / P95 | Grid fix median / P95 | Optimized median / P95 | Recovered median time | Residual over original |
| --- | ---: | ---: | ---: | ---: | ---: |
| DX12 | 7.97 / 8.72 ms | 10.53 / 10.96 ms | 8.81 / 9.46 ms | 1.72 ms | 0.83 ms |
| Vulkan | 6.86 / 7.29 ms | 9.18 / 9.54 ms | 8.27 / 8.82 ms | 0.91 ms | 1.40 ms |

In the separate six-scene quality replay, `vitrine_clear` returned 9.42 / 20.03 ms DX12 and 7.71 / 8.35 ms Vulkan at 1 SPP. The high DX12 tail did not reproduce in either isolated optimized run. The 4 SPP replay measured 24.58 / 24.83 ms DX12 and 20.93 / 21.41 ms Vulkan. There is no matched 4 SPP performance claim.

The 24 reconstructed PNGs from `vitrine_clear`, `vitrine_frosted`, `vitrine_water`, `pane`, `water_total_internal` and `fog_beams` matched their accepted images byte for byte across both APIs at 1 and 4 SPP. The original 1 SPP grid phase deviation was 0.392 on both APIs. The final deviation was 0.019 DX12 and 0.020 Vulkan, in 8-bit luminance levels. At 1 SPP the final full-frame RGB MAE against Cycles is 1.116 DX12 and 1.113 Vulkan. At 4 SPP it is 0.638 and 0.639. The residual differences in broader lamp and sphere reflections are visible against the fixed reference.

The moving vitrine from the hybrid rebuild is absent on this branch. The filter rejected that name before it launched a render. The motion checks used `slide` and `water_entry_wall` instead. Both backends in `slide` and DX12 in `water_entry_wall` matched the pre-optimization arrivals at 1 and 4 SPP. Vulkan water has a mean per-channel change of 0.403 at 1 SPP and 0.202 at 4 SPP, on the 8-bit display scale. The table separates the existing grid correction from the performance change.

| Moving `water_entry_wall` | Original MAE | Grid fix MAE | Optimized MAE |
| --- | ---: | ---: | ---: |
| DX12, 1 SPP | 1.677 | 1.816 | 1.816 |
| Vulkan, 1 SPP | 1.669 | 1.811 | 1.800 |
| DX12, 4 SPP | 0.814 | 0.767 | 0.767 |
| Vulkan, 4 SPP | 0.816 | 0.768 | 0.767 |

The original water replays match the tracked PNGs. The 1 SPP water error relative to that original appeared with the grid correction. The performance change preserved or slightly improved the error of the corrected build. These checks compare the arrival frame and do not measure flicker throughout the move.

Research references and limitations are listed under [D116](../research-credits.md).
