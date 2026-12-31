# Path fog beam sampling and reconstruction

Baseline d708a736f. RTX 4090, driver 621.47. Existing `fog_beams`, `fog_clear`, `fog_soft_shadow` fixtures. Fixed camera, native 1920 × 1080, full lighting coverage, hardware rays, six bounces, roulette enabled and one RR F evaluation. The Cycles 8192 SPP denoised references are the existing fixture images. DX12 verified Agility 620. Standard DXC 1.8.2502.8 and continuation override 1.9.2609.5 were the same before and after.

## Volume sampling and guidance

The original estimator picks an exponential free flight before connecting a light. Most draws close to the blue beam's tip miss the cone. Use the cone-clipped equiangular proposal for zero-radius spots with zero angular floor. Keep Beer attenuation over the full prefix and use the distance PDF and light-selection probability in the estimator. At a sampled free flight, exclude the direct punctual spot estimate on segments covered by the new estimator. The free flight still determines continuation and the original connections for other emitters. Each eligible segment has at most one additional light visibility query. Camera SPP and bounce budget are the same. The specialization requires both a scattering material and an active eligible spot.

The spot-only trial restored the tip but left the wall-floor dark line. The original RR guide kept the boundary between the wall and floor visible even where medium scattering dominates. The final candidate estimates the probability that the camera ray scatters before reaching the guide receiver along its straight, index-matched segments. It weights surface normal, albedo and roughness cues by the relative surface and medium response. This is a guide approximation. The noisy radiance, depth and motion remain in the existing RR interface. No additional filter, history textures or full camera paths.

Research and attribution are in [D115 and related sources](../research-credits.md). The cone support and inverse-square proposal follow D82 and D102, using Tileink's existing geometric derivation. The guide weighting is a local approximation motivated by Hofmann et al.'s separation of volume and surface support. Their neural reconstruction and additional history are outside this implementation. No external shader code was copied.

## Initial DX12 results

GPU milliseconds are the sum of per-submission timestamps for the frame. The first ten of 31 frames were excluded. Readbacks follow each measured frame. FPS inferred from these intervals describes offscreen GPU throughput.

| Scene and SPP | Median GPU ms | P95 GPU ms | Whole image RGB MAE vs Cycles |
| --- | ---: | ---: | ---: |
| fog_beams, 1 | 17.38 → 18.88 | 18.10 → 19.05 | 1.447 → 0.894 |
| fog_beams, 4 | 56.29 → 63.08 | 57.67 → 65.16 | 1.209 → 0.836 |
| fog_soft_shadow, 1 | 16.87 → 17.01 | 17.21 → 17.94 | 0.808 → 0.599 |

MAE units are 8-bit display levels. In the blue tip crop (1340, 173, 104 × 76), the DX12 1 SPP MAE fell from 11.85 to 2.23. Across columns 320 to 1599, the absolute y=726 to y=727 row step fell from 1.35 to 0.07. Cycles measures 0.04 there. The clear-air control matched its baseline.

## Recovering GPU time

The initial guided version estimated punctual spot lighting on every eligible fog segment. The next trial restricts it to camera rays and the segments immediately following delta events. Diffuse and volume continuations use their existing free-flight estimator for every light. Eligible segments skip punctual spots during candidate evaluation rather than discarding them after the reservoir choice. The first trial preserved the blue tip and wall-floor improvements within the same 1 SPP budget. The aggregate error is higher than with guided sampling on every volume segment.

| Backend, 1 SPP | Baseline GPU median | All segments | Camera and delta segments |
| --- | ---: | ---: | ---: |
| DX12 | 17.38 ms | 18.88 ms | 17.65 ms |
| Vulkan | 14.81 ms | 16.42 ms | 15.04 ms |

An algebraic trial combined the two Beer factors and cancelled the inverse-square factor against the equiangular PDF. Its measured 1 SPP medians after narrowing the glass change were 18.09 ms DX12 and 16.06 ms Vulkan. The prior connection weighting and incident helper were restored. The cone-plane rejection remains ahead of its angle evaluations.

The final specialization omits glass Fresnel stratification for scattering palettes with no refractive interface in an exterior with IOR 1. A programmable material or a candidate with a different IOR or dispersion conservatively retains the branch. Index-matched fog cannot make a dielectric Fresnel choice. The primary refracted and interior paths are retained where refraction is possible.

With the narrower glass change but before that specialization, the 1 SPP medians were 17.35 ms DX12 and 16.12 ms Vulkan. The final index-matched variant measured 17.87 ms and 15.03 ms. Replays include run-to-run variation. The final DX12 and Vulkan P95s were 18.45 and 15.11 ms, compared with 18.10 and 15.48 ms in the original renderer.

| fog_beams | Baseline GPU median | Final GPU median | Baseline GPU P95 | Final GPU P95 |
| --- | ---: | ---: | ---: | ---: |
| DX12, 1 SPP | 17.38 ms | 17.87 ms | 18.10 ms | 18.45 ms |
| Vulkan, 1 SPP | 14.81 ms | 15.03 ms | 15.48 ms | 15.11 ms |
| DX12, 4 SPP | 56.29 ms | 57.58 ms | 57.67 ms | 61.79 ms |
| Vulkan, 4 SPP | 47.86 ms | 46.16 ms | 48.59 ms | 46.94 ms |

At 1 SPP, the final blue tip MAE is 2.565 on DX12 and 2.546 on Vulkan. The absolute row steps are 0.064 and 0.066, from 1.346 and 1.369. The final scene-level MAEs are 1.091 and 1.092. Moving fog or moving occluders are outside this fixed-camera comparison.
