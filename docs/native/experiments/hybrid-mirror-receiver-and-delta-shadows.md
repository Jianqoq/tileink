# Planar reflection motion, reflected illumination and delta shadows

The baseline is the hybrid rebuild at `cba91ba3` with the H48 optics changes.
Use the existing 1920 × 1080 snapshot cameras, six optical events, the RTX 4090,
hardware queries, REBLUR and DLAA. Compare against the fixed 8192 SPP denoised
Cycles PNG and the existing Path 4 SPP captures. Frame times are outside this
quality review.

## Mirror diagnosis

The background and orange receiver in the moving-object fixtures are visible
only through the mirror. The baseline DX12 rebuild centers the reflected object
around x = 738 in all three captures. The Cycles centers are 738.0, 959.3 and
1180.8. The raw final-pose capture centers the object at 1177.0 and also shows
the displaced shadow. The raw rail image contains the reflected rail and its
projection on the exterior wall. The comparison isolates the stale silhouette
to reconstruction.

The old-before-rebuild solution and limits are recorded in
[Reflected receiver motion and lighting](../snapshot-review.md#reflected-receiver-motion-and-lighting).
The rebuild kept the main surface guides for ideal opaque mirrors. A stationary
mirror plane supplies neither the position of a moving reflected receiver nor
the guide for denoising that receiver's diffuse light. This is also visible in
the raw `double_shell` backdrop and `textured_mesh_light` floor in the
mirror. Their noisy colored radiance is already present before reconstruction.

Use the existing optical path to unfold eligible planar mirror chains into the
virtual scene. Reflect the actual receiver position and normal through the
series of planes in reverse order. Reflect its previous position through the
previous planes to compute motion. Reuse the optical guide, existing REBLUR
pass and external-AA input. For a matte receiver the transported signal uses
its projected normal, depth and a diffuse footprint. An exact emitter remains a
separate color term. Rough and curved mirrors retain ordinary reconstruction.
In mixed scenes the hardware reflection and transmission passes write disjoint
pixels of the shared optical buffer. No scene coordinates enter the renderer.

In an initial DX12 trial with just mirror PSR, the middle and final centers
were 949.5 and 1175.6. The guides restored the moving silhouettes. The result
still contained isolated orange history remnants. The rail moved to the correct
position inside the mirror. Its hard shadow on the outside wall needed separate
treatment.

The previous-visible receiver can differ from the current one when a moving
object leaves a region of the reflection. Reject history for a stationary
receiver when the final reflected segment crosses a swept caster bound. Reuse
the existing bounds and invalid-motion convention. Native-resolution external
AA can retain color around invalid motion. The finish stage takes the current
composed signal on those pixels.

The corrected centers are 959.50 and 1180.59 on both backends. The reference
reads 959.30 and 1180.76. Whole-image error is measured in 8-bit RGB codes.
The noise statistic is absolute residual against the mean of the four
neighbors in the reported flat region.

| Case | Metric | DX12 | Vulkan |
| --- | --- | ---: | ---: |
| mirror_object_mid | RGB MAE to Cycles | 3.717 → 1.541 | 3.720 → 1.541 |
| mirror_object_end | RGB MAE to Cycles | 3.471 → 1.648 | 3.474 → 1.648 |
| mirror_rail_disocclusion | RGB MAE to Cycles | 2.415 → 1.422 | 2.414 → 1.422 |
| double_shell | Back-wall noise at `[656,1233) × [231,438)` | 2.704 → 0.079 | 2.705 → 0.079 |
| textured_mesh_light | Floor in the mirror at `[484,882) × [826,869)` | 4.652 → 0.094 | 4.647 → 0.095 |

The older candidate with exact point-light visibility and PSR still showed
orange remnants. The disocclusion check removes them and keeps the point-lit
shadow sharp. On DX12 end, the count of errors above 64 codes went from
32,610 at baseline to 72 with the incomplete candidate and 1,951 after
rejecting invalid history. The current-only area has harder subpixel
emissive-stripe edges. Its local MAE improved from 2.895 to 2.776 and the
orange centroid matches Cycles. In the double reflection, the low-energy
parts of the colored spheres and their shadows still differ from Cycles.

## Independent point-light visibility

The exterior wall routes the point light through the same direct-light
reservoir and reconstruction as the emissive strips. A hard shadow from a
zero-radius source needs one exact visibility query for the selected receiver.
If the zero-radius analytic prefix fits the existing direct candidate budget,
evaluate that prefix separately and condition the continuous light proposal on
the remaining range. Composite its exact, material-weighted color beside
the other unfiltered direct terms. The over-budget case still samples the
entire range. At a projected mirror receiver the same analytic contribution
is kept apart from noisy lighting before REBLUR.

This reinstates the path ownership principle of D84 for the rebuilt pipeline.
The sampler and the temporal/spatial reservoir reuse reject samples outside
the conditional range. The configured candidate count and the number of final
AA passes are unchanged. When the prefix is active its lights can require
additional visibility queries.

## Rough transmission speckles

The liquid-glass check uses flat pixels of the Cycles background in
`[380,1530) × [355,510)`. A flat pixel has at most one RGB code of reference
change to each of its four neighbors. On these pixels the H48 Vulkan raw
transmission has 55,422 values whose largest positive channel residual is
greater than four codes above the four-neighbor mean. After REBLUR the count
is 492 in the transmission layer and 122 in the beauty readback. Its raw
reflection count is 179 and its clean reflection count is zero in this
crop. The latest H48 fixture has 113 / 117 excess pixels on DX12 / Vulkan,
respectively, and the Cycles fixture has zero. Restricting the measurement to
flat reference neighborhoods excludes physical highlight boundaries.

One candidate reused the existing eight diffuse directions but staggered
radial strata across the four camera rays. The DX12 excess-pixel count
changed from 116 to 114. The white sphere's mean absolute neighbor residual
rose from 1.905 to 2.047 and its reference MAE rose from 3.810 to 4.019.
Rays from different initial microfacet strata can hit different receivers.
That candidate was discarded.

Splitting each eligible matte receiver into four equal-measure cosine strata
lowered the DX12 white-sphere residual from 1.904 to 1.288 and its reference
MAE from 3.812 to 3.156. The background count went from 113 to 110. Of the 110
pixels, 107 were already present in the first image. The DX12 and Vulkan H48
images had 106 excess-pixel coordinates in common. This made the residual
speckles a separate sampling problem from the foreground's mean grain.

The ordinary R2 function adds the same temporal pair at all scattering
dimensions. For a fixed pixel the difference of the first coordinates of
two domains is constant modulo one. A numerical check used frames 0 to 31,
1,024 pixel keys, and dimensions 245 and 253. Divide the square of their
first coordinates into 4 × 4 cells. The original average number of occupied
cells was 7.02 of 16, XOR ranking gave 7.68, an odd affine permutation of
each aligned block gave 7.92, and the existing mixed block permutation used
by Tileink's path sampler gave 14.72. The last candidate keeps each marginal
32-frame point set and changes how the optical domains are paired.

That replay moved every marked DX12 speckle and changed the counts to 98
on DX12 and 115 on Vulkan. The DX12 white-sphere residual increased to 1.394
relative to the four-sample result. The full-image water error also rose
relative to that result. We retained the four strata at the matte receiver
and removed the ranking experiment. The glass background still has isolated
speckles. Their movement demonstrates sensitivity to the optical sample
sequence.

| Retained result | DX12 | Vulkan |
| --- | ---: | ---: |
| Liquid-glass white-sphere neighbor residual | 1.904 → 1.288 | 1.905 → 1.290 |
| Liquid-glass white-sphere MAE to Cycles | 3.812 → 3.156 | 3.808 → 3.158 |
| Liquid-glass background excess pixels | 113 → 110 | 117 → 113 |
| Water white-sphere MAE to Cycles | 2.031 → 1.736 | 2.031 → 1.736 |
| Frosted-glass full-image MAE to Cycles | 4.074 → 4.057 | 4.076 → 4.065 |
| Frosted-glass white-sphere MAE to Cycles | 8.033 → 8.085 | 8.030 → 8.089 |
| Clear-glass full-image MAE to Cycles | 2.600 → 2.603 | 2.600 → 2.601 |
| Ordinary glass caustic full-image MAE to Cycles | 1.121 → 0.382 | 1.126 → 0.382 |

The ordinary caustic image benefits from precise point-light shadows on the
floor. The four-sample optical change applies only to the existing wide
closed-transmission path at the first eligible matte receiver. The added
samples start at that receiver and keep the incoming segment, the bounce
limit and the existing denoiser. Effective BSDF density in the MIS weights
uses the actual number of draws. The relative timing of that branch remains
unmeasured.

## Verification

The snapshot comparison refreshed 12 scenes on each backend. The moving
single- and double-mirror numeric checks passed on both APIs. The point-light
check passed with the exact budget and with a one-candidate reservoir. It
checks agreement with the isolated sources and preserves the single-selected
sample check in the over-budget case. DX12 snapshot captures loaded Agility
620. The DX12 numeric runner used the system runtime, build 616. Release
Clippy completed on both backends. The optical stage compilation check
passed DXIL and SPIR-V for the hardware and software traversal layouts.

## Research and credit

- Alexey Panteleev, NVIDIA, 2020. The virtual receiver is obtained by unfolding the ideal mirror transform. Tileink uses its own optical walker, pose buffers and reconstruction bindings. [Rendering Perfect Reflections and Refractions in Path-Traced Games](https://developer.nvidia.com/blog/?p=19536)
- NVIDIA RTX, NRD v4.18.0. PSR guide semantics, normalized hit distance and the first non-mirror receiver. The filter is the existing optional NRD integration. [NRD Integration](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/README.md)
- Henning Zimmer, Fabrice Rousselle, Wenzel Jakob, Oliver Wang, David Adler, Wojciech Jarosz, Olga Sorkine-Hornung and Alexander Sorkine-Hornung, 2015. The motion and reliability of distinct paths can differ. Background for keeping exact delta lighting and diffuse noise separate. [Path-space Motion Estimation and Decomposition for Robust Animation Filtering](https://studios.disneyresearch.com/2015/07/24/path-space-motion-estimation-and-decomposition-for-robust-animation-filtering/)
- Benedikt Bitterli, Chris Wyman, Matt Pharr, Peter Shirley, Aaron Lefohn and Wojciech Jarosz, 2020. ReSTIR's proposals and reuse need a common sample domain. Tileink keeps the existing reservoir for the remaining light integral. [Spatiotemporal Reservoir Resampling for Real-Time Ray Tracing with Dynamic Direct Lighting](https://research.nvidia.com/publication/2020-07_spatiotemporal-reservoir-resampling-real-time-ray-tracing-dynamic-direct)
- Matt Pharr, Wenzel Jakob, Greg Humphreys, 2023. Zero-radius light visibility and the area-light integral have different sampling requirements. Stratification partitions a sampling domain while preserving the integral. [Point Lights](https://pbr-book.org/4ed/Light_Sources/Point_Lights) · [Area Lights](https://pbr-book.org/4ed/Light_Sources/Area_Lights) · [Stratified Sampler](https://pbr-book.org/4ed/Sampling_and_Reconstruction/Stratified_Sampler)
- Tobias Zirr, Johannes Hanika and Carsten Dachsbacher, 2018. Background on the variance from rare high-contribution paths and the energy error of blanket outlier rejection. The comparison uses the existing denoiser and tests sampling changes. [Reweighting Firefly Samples for Improved Finite-Sample Monte Carlo Estimates](https://cg.ivd.kit.edu/publications/2018/rwmc/reweighting-fireflies-preprint.pdf)
- Brent Burley, 2020. Independent sequence padding through nested uniform shuffling. Eric Heitz, Laurent Belcour, Victor Ostromoukhov, David Coeurjolly and Jean-Claude Iehl, 2019. Power-of-two sample ranking preserves a marginal sample set. The optical candidate reuses Tileink's existing block permutation on fixed-point R2. [Practical Hash-based Owen Scrambling](https://jcgt.org/published/0009/04/01/) · [A Low-Discrepancy Sampler that Distributes Monte Carlo Errors as a Blue Noise in Screen Space](https://www.siggraph.org/wp-content/uploads/2019/07/Open-Access-for-SIGGRAPH-2019-Talks.html)
- NVIDIA RTX teams. The RTXPT tutorial and RTXDI integration are background for independent secondary shading, reservoir inputs, and grouping proposals. No SDK code is reused in this change. [RTXPT reflection and hit lighting](https://github.com/NVIDIA-RTX/RTXPT/blob/main/Docs/intro/step-2.md) · [RTXPT reflection sampling](https://github.com/NVIDIA-RTX/RTXPT/blob/main/Docs/intro/step-3.md) · [RTXPT continuation](https://github.com/NVIDIA-RTX/RTXPT/blob/main/Docs/intro/step-6.md) · [RTXPT direct light streams](https://github.com/NVIDIA-RTX/RTXPT/blob/main/Docs/intro/step-8.md) · [RTXDI Integration](https://github.com/NVIDIA-RTX/RTXDI/blob/main/Doc/Integration.md) · [RTXDI ReSTIR GI](https://github.com/NVIDIA-RTX/RTXDI/blob/main/Doc/RestirGI.md) · [Path Tracing Performance Whitepaper](https://github.com/NVIDIA-RTX/Whitepapers/blob/main/pt_performance_whitepaper/README.md)
