# Harbor rendering measurements

> Historical results from before 3D lighting was removed. For the current rendering behavior and tests, see [surface materials](surface-materials.md).

Paired release captures on the same Windows device. Desktop DX12 and Vulkan use separate executables. FPS is wall throughput including recording, mandatory waits and queue synchronization. GPU is the sum of available queue timestamps in ms per frame, excluding uninstrumented transfers and captures. MiB is peak reported device-local usage during the measured run, including driver allocations. It is not an estimate from attachment sizes. Short runs are sensitive to scheduling. Small deltas alone do not establish a speedup.

The two images use the same camera, inputs and exposure. RGB reports mean absolute error and maximum channel delta on the 0–255 scale. Motion is mean absolute second difference of luma over 16 presented frames, then the percentage above 16. This includes actual motion and changing contrast. Inspect the replay for ghosting, flicker and newly visible detail. Lower scores can also result from blur. Timed frames exclude the PNG and motion readbacks.

The [temporal stability follow-up](temporal-stability.md) measures the same moving harbor with depth-aware TAA, filtered geometry, shadow page transitions, directional clipmaps and SMRT.

## 1. Review fixes

Three-run medians. The live hardware ray test deforms a 10,368-triangle grid. The first scene interleaves mesh revisions to exercise temporal identity. The second also updates probes. TAA recovered history after the ordering fix. Its additional work and higher motion score are real. The pose capture uses 12 warm-up and 48 timed frames.

| Capture | API | FPS | GPU ms | MiB | RGB mean / max | Motion | >16 (%) |
|---|---|---:|---:|---:|---:|---:|---:|
| Interleaved poses | DX12 | 249.3 → 242.4 | 0.9728 → 1.0107 | 416.26 → 416.26 | 0.11520 / 153 | 0.14729 → 0.15587 | 0.2830 → 0.3285 |
| Interleaved poses | Vulkan | 218.7 → 221.2 | 0.9867 → 1.0277 | 455.33 → 455.33 | 0.11518 / 153 | 0.14729 → 0.15587 | 0.2830 → 0.3285 |
| Posed GI | DX12 | 163.1 → 171.1 | 1.3373 → 1.3373 | 417.82 → 417.82 | 0.00001 / 1 | 0.16300 → 0.16300 | 0.3279 → 0.3279 |
| Posed GI | Vulkan | 176.2 → 181.3 | 1.3644 → 1.3621 | 456.83 → 456.83 | 0.00001 / 1 | 0.16302 → 0.16302 | 0.3279 → 0.3279 |

## 2. Water shadow pages

Breakwater harbor, 1920×1080 TAA, 20 warm-up and 90 timed frames per run, three alternating runs per variant. The receiver histogram now includes the visible ocean, even over sky pixels. Fine pages share the existing atlas with land. A missing page falls back to its parent, with a gradual transition near missing neighbours. On the straight hull shadow (46 scanlines), RMS residual about a fitted line fell from 0.765 to 0.207 px and the 10–90% transition narrowed from 4.99 to 2.17 px. More distinct shadows also raise the temporal score slightly.

| Capture | API | FPS | GPU ms | MiB | RGB mean / max | Motion | >16 (%) |
|---|---|---:|---:|---:|---:|---:|---:|
| Still | DX12 | 348.0 → 348.1 | 2.1924 → 2.1965 | 472.88 → 472.88 | 0.05965 / 109 | 1.53528 → 1.54343 | 2.1720 → 2.2165 |
| Still | Vulkan | 362.9 → 361.9 | 2.3406 → 2.3362 | 461.96 → 461.96 | 0.05966 / 109 | 1.53509 → 1.54324 | 2.1717 → 2.2162 |
| Waves | DX12 | 339.6 → 341.0 | 2.2845 → 2.2794 | 472.88 → 472.88 | 0.05940 / 109 | 5.64411 → 5.65326 | 9.7054 → 9.7500 |
| Waves | Vulkan | 347.0 → 349.0 | 2.4340 → 2.4301 | 461.96 → 461.96 | 0.05941 / 109 | 5.64394 → 5.65309 | 9.7050 → 9.7496 |
| Rays + GI | DX12 | 329.4 → 335.6 | 2.4033 → 2.4003 | 711.34 → 711.34 | 0.01420 / 46 | 5.61000 → 5.61419 | 9.6582 → 9.6750 |
| Rays + GI | Vulkan | 302.8 → 310.4 | 2.5653 → 2.5713 | 756.89 → 756.89 | 0.01420 / 46 | 5.60985 → 5.61403 | 9.6578 → 9.6746 |


## 2b. Directional self-shadowing

Same harbor workload, separate three-run comparison. A solitary inclined plane lost up to 49 codes because an incidence clamp underestimated the receiver depth gradient. Use the geometric triangle plane, including analytic visibility-buffer derivatives, and only guard the singular denominator. This removes the repeating bands on faceted crowns. Occlusion by an upper tier still casts onto the next tier. The raster runs lost about 3–4% in wall FPS, with much smaller GPU deltas. The ray control was unchanged in the images. A small light leak remains on the right of the lower crown at grazing incidence. Raising the atlas from 4096 to 8192 reduces it only partially. Vertical bands that remain when all shadows are off are the mesh facets.

| Capture | API | FPS | GPU ms | MiB | RGB mean / max | Motion | >16 (%) |
|---|---|---:|---:|---:|---:|---:|---:|
| Harbor | DX12 | 333.5 → 323.5 | 2.2845 → 2.2927 | 472.88 → 472.88 | 0.01305 / 15 | 5.65326 → 5.65368 | 9.7500 → 9.7574 |
| Harbor | Vulkan | 343.5 → 333.5 | 2.4239 → 2.4158 | 461.96 → 461.96 | 0.01303 / 15 | 5.65309 → 5.65349 | 9.7496 → 9.7570 |
| Still | DX12 | 350.5 → 335.2 | 2.1893 → 2.1914 | 472.88 → 472.88 | 0.01253 / 15 | 1.54343 → 1.54397 | 2.2165 → 2.2239 |
| Still | Vulkan | 359.8 → 348.5 | 2.3376 → 2.3260 | 461.96 → 461.96 | 0.01251 / 15 | 1.54324 → 1.54376 | 2.2162 → 2.2235 |
| Ray control | DX12 | 313.1 → 317.9 | 2.4218 → 2.4556 | 711.34 → 711.34 | 0.00000 / 0 | 5.61419 → 5.61419 | 9.6750 → 9.6750 |
| Ray control | Vulkan | 316.7 → 312.8 | 2.5607 → 2.5628 | 756.89 → 756.89 | 0.00000 / 0 | 5.61403 → 5.61403 | 9.6746 → 9.6746 |

## 3. GPU pose refit

Three-run medians, one constantly regenerated 10,368-triangle pose plus a static mesh. Timings include deformation and GPU vertex gather. Old CPU readback stalls appear in wall time. The CPU still schedules dispatches and supplies conservative joint bounds. Native queries use GPU vertices, update the animated BLAS and TLAS into separate allocations, and reuse static BLAS. Compute traversal refits contiguous BVH ranges on GPU. Shaded one-shot CPU export snapshots are independent. All 16 motion frames matched byte for byte per API.

| Capture | API | FPS | GPU ms | MiB | RGB mean / max | Motion | >16 (%) |
|---|---|---:|---:|---:|---:|---:|---:|
| TAA + hardware rays | DX12 | 154.7 → 283.1 | 1.0209 → 0.6124 | 416.26 → 417.37 | 0.00000 / 0 | 0.15513 → 0.15513 | 0.3259 → 0.3259 |
| TAA + hardware rays | Vulkan | 223.2 → 324.7 | 1.0295 → 0.6433 | 455.33 → 456.46 | 0.00000 / 0 | 0.15513 → 0.15513 | 0.3259 → 0.3259 |


## 4. Mixed GPU visibility

16,384 instances including three virtual meshes, two materials, four shadow cascades and a moving 1080p TAA camera. Three interleaved runs per build. Previously one virtual draw disabled indirect culling for every ordinary mesh. Instance slots now switch between the two sources in draw order. The first implementation regressed on DX12. Stable motion IDs now bypass redundant hash lookups, and unchanged model transforms share the camera transform. More candidates and indirect arguments remain on the device. GPU time increased on three captures, but wall throughput improved on all four. The rapid, high-contrast pan dominates the motion score.

| Capture | API | FPS | GPU ms | MiB | RGB mean / max | Motion | >16 (%) |
|---|---|---:|---:|---:|---:|---:|---:|
| Indexed pages | DX12 | 224.6 → 276.9 | 0.8181 → 0.9062 | 188.16 → 240.48 | 0.00000 / 0 | 42.05402 → 42.05267 | 36.9025 → 36.9046 |
| Indexed pages | Vulkan | 274.9 → 354.8 | 0.9461 → 0.9981 | 174.39 → 235.21 | 0.00000 / 0 | 42.05402 → 42.05267 | 36.9025 → 36.9046 |
| Streamed pages | DX12 | 245.6 → 266.6 | 1.4326 → 1.4746 | 254.30 → 307.13 | 0.00000 / 0 | 42.02797 → 42.02662 | 36.9156 → 36.9178 |
| Streamed pages | Vulkan | 275.6 → 293.1 | 1.5408 → 1.4990 | 255.83 → 328.71 | 0.00000 / 0 | 42.02797 → 42.02662 | 36.9156 → 36.9178 |


## 5. Graphics profiles

Same Harbor route, authored settings versus each applied in-game profile. Low uses FXAA. Medium and above use TAA. High and Ultra also enable dynamic probes. Streaming limits govern content admission, not render targets or total device memory. No preset requires an NVIDIA runtime.

| Capture | API | FPS | GPU ms | MiB | RGB mean / max | Motion | >16 (%) |
|---|---|---:|---:|---:|---:|---:|---:|
| Low | DX12 | 334.1 → 376.5 | 2.3644 → 2.1187 | 472.88 → 276.21 | 2.14810 / 177 | 5.65368 → 5.10939 | 9.7574 → 9.1374 |
| Low | Vulkan | 350.6 → 339.2 | 2.5023 → 2.1716 | 461.96 → 246.33 | 2.14803 / 177 | 5.65349 → 5.10896 | 9.7570 → 9.1367 |
| Medium | DX12 | 334.1 → 295.9 | 2.3644 → 2.2774 | 472.88 → 346.57 | 0.30926 / 103 | 5.65368 → 5.63950 | 9.7574 → 9.7101 |
| Medium | Vulkan | 350.6 → 337.2 | 2.5023 → 2.3942 | 461.96 → 316.14 | 0.30927 / 103 | 5.65349 → 5.63931 | 9.7570 → 9.7097 |
| High | DX12 | 334.1 → 239.1 | 2.3644 → 2.6808 | 472.88 → 494.39 | 0.64716 / 77 | 5.65368 → 5.64635 | 9.7574 → 9.7584 |
| High | Vulkan | 350.6 → 288.8 | 2.5023 → 2.7897 | 461.96 → 464.39 | 0.64718 / 77 | 5.65349 → 5.64616 | 9.7570 → 9.7579 |
| Ultra | DX12 | 334.1 → 279.2 | 2.3644 → 2.7935 | 472.88 → 1070.33 | 0.69758 / 95 | 5.65368 → 5.64608 | 9.7574 → 9.7564 |
| Ultra | Vulkan | 350.6 → 247.7 | 2.5023 → 2.9409 | 461.96 → 1040.33 | 0.69760 / 95 | 5.65349 → 5.64588 | 9.7570 → 9.7559 |


## 6. Water and secondary visibility

Three alternating trials, medians. Before the change, water used raster shadows and planar or screen reflections even when mesh rays were on. The new path shares the wave intersection, traces both signals, and consumes the reconstructed field. NRD costs ~0.3 ms extra. DX12 RR throughput was noisy (65.6–203.4 FPS). Underwater and wake shots introduce new content, so higher motion differences include real detail. The wake test drives the stern at 12 m/s. The underwater interface refracts the environment and approximates total internal reflection with water radiance. It does not trace offscreen air-side geometry.

| Capture | API | FPS | GPU ms | MiB | RGB mean / max | Motion | >16 (%) |
|---|---|---:|---:|---:|---:|---:|---:|
| Harbor | DX12 | 321.7 → 320.3 | 2.2999 → 2.3264 | 472.88 → 473.00 | 0.76607 / 150 | 5.65368 → 5.63531 | 9.7574 → 9.7600 |
| Harbor | Vulkan | 337.8 → 342.4 | 2.4369 → 2.4388 | 461.96 → 461.96 | 0.76607 / 150 | 5.65349 → 5.63512 | 9.7570 → 9.7596 |
| Submerged | DX12 | 626.8 → 679.4 | 1.0260 → 0.9083 | 472.88 → 473.00 | 44.86147 / 241 | 0.55916 → 2.17308 | 0.6835 → 3.5327 |
| Submerged | Vulkan | 623.4 → 709.2 | 1.1950 → 1.0691 | 461.96 → 461.96 | 44.86148 / 241 | 0.55916 → 2.17309 | 0.6835 → 3.5325 |
| Wake | DX12 | 507.7 → 517.5 | 1.3404 → 1.3507 | 472.88 → 473.00 | 16.04055 / 214 | 4.14404 → 4.83017 | 5.8679 → 6.7055 |
| Wake | Vulkan | 535.5 → 520.0 | 1.3986 → 1.4247 | 461.96 → 461.96 | 16.04056 / 214 | 4.14407 → 4.83022 | 5.8680 → 6.7056 |
| NRD | DX12 | 322.7 → 289.9 | 2.5426 → 2.8385 | 817.21 → 817.21 | 2.96306 / 150 | 5.59706 → 5.40734 | 9.6592 → 9.3842 |
| NRD | Vulkan | 324.7 → 287.5 | 2.5879 → 2.8681 | 862.46 → 862.46 | 2.96083 / 150 | 5.59692 → 5.40590 | 9.6584 → 9.3818 |
| RR | DX12 | 195.7 → 175.4 | 4.3039 → 4.1001 | 1145.26 → 1145.26 | 4.67448 / 158 | 3.23542 → 3.49449 | 3.6250 → 4.1630 |
| RR | Vulkan | 203.6 → 197.9 | 4.1175 → 4.1933 | 1269.64 → 1269.64 | 4.67628 / 160 | 3.23629 → 3.49529 | 3.6251 → 4.1620 |


## 7. Dynamic indirect light

Reweight the previous irradiance by source energy and shorten history on changed hits. Distance moments emphasize the probe direction to reduce bleeding through walls. The last light turning off now clears the old radiance in the first update. No extra probe rays. The harbor loop has almost constant lighting. Its flat motion score does not measure adaptation latency.

| Capture | API | FPS | GPU ms | MiB | RGB mean / max | Motion | >16 (%) |
|---|---|---:|---:|---:|---:|---:|---:|
| Harbor | DX12 | 287.5 → 270.3 | 2.5805 → 2.6040 | 475.45 → 475.45 | 0.00000 / 0 | 5.62799 → 5.62799 | 9.7537 → 9.7537 |
| Harbor | Vulkan | 298.7 → 299.5 | 2.7657 → 2.7654 | 464.39 → 464.39 | 0.00000 / 1 | 5.62781 → 5.62781 | 9.7532 → 9.7532 |
| Ray shadows | DX12 | 297.2 → 280.7 | 2.5580 → 2.4924 | 711.34 → 711.34 | 0.00000 / 0 | 5.58891 → 5.58891 | 9.6548 → 9.6548 |
| Ray shadows | Vulkan | 317.9 → 307.4 | 2.6221 → 2.6337 | 756.89 → 756.89 | 0.00000 / 0 | 5.58876 → 5.58876 | 9.6544 → 9.6544 |
| Posed geometry | DX12 | 227.7 → 230.1 | 2.1514 → 2.1606 | 419.12 → 419.12 | 0.00000 / 1 | 0.16300 → 0.16300 | 0.3279 → 0.3279 |
| Posed geometry | Vulkan | 240.6 → 243.9 | 2.1004 → 2.1025 | 457.96 → 457.96 | 0.00000 / 1 | 0.16302 → 0.16302 | 0.3279 → 0.3279 |


## 7b. Temporal coverage and ocean motion

Track a near-flush edge only when both layers have matching velocity and depth in both views. The original threshold discarded borrowed history at 1.5 px/frame. Track the procedural sea using its own camera homography instead of IDs of hidden geometry. Bilinear taps reject newly revealed water. This fixes the submerged island silhouette. It still approximates waves by the mean plane and does not track individual glints. No change to the FXAA, MSAA-only or DLSS resolves.

For a 27-row window edge at y=249–275, infer the edge from integrated green coverage and subtract the mean translation each frame. Mean absolute row error was 0.214 → 0.081 px on both APIs. In adjacent 60-column strips starting at x=1710, y=460–529, mean absolute temporal green second differences were 3.7 and 11.2 before, 4.5 and 4.1 after. The two sides are closer. Some sheltered water has higher contrast. Timings are medians of three alternating runs.

| Capture | API | FPS | GPU ms | MiB | RGB mean / max | Motion | >16 (%) |
|---|---|---:|---:|---:|---:|---:|---:|
| Harbor TAA | DX12 | 333.3 → 337.2 | 2.2979 → 2.2876 | 473.00 → 473.00 | 0.12043 / 9 | 5.63531 → 2.82695 | 9.7600 → 2.7698 |
| Harbor TAA | Vulkan | 353.0 → 344.9 | 2.4358 → 2.4413 | 461.96 → 461.96 | 0.12044 / 9 | 5.63512 → 2.82683 | 9.7596 → 2.7694 |
| NRD + TAA | DX12 | 292.5 → 285.7 | 2.8580 → 2.8774 | 817.21 → 817.21 | 1.23576 / 96 | 5.40734 → 2.69222 | 9.3842 → 2.5899 |
| NRD + TAA | Vulkan | 290.3 → 292.3 | 2.8813 → 2.8656 | 862.46 → 862.46 | 1.23557 / 96 | 5.40590 → 2.69220 | 9.3818 → 2.5896 |

## 8. Island streaming and shared assets

Live Breakwater Play comparison after 130 setup updates. The camera and authored weather match. After 20 warm-up draws, sample 90 game views without advancing simulation. This measures steady renderer throughput, excluding streaming latency, UI and simulation. Queue timing uses completed profiles and may lag the recorded frame. Then inject W and advance the fixed clock for 16 frames. A complete Harbor.glb is compared with an archipelago made of the same home port plus 48 persistent anchors, four reusable detailed settlements and four reusable skyline models. Each skyline uses the same seeded layout, all seven cottages, lighthouse, pier and extents. The 2,400 m proxy range covers all 48 external islands across the playable area. Solid colors in this scene do not measure texture streaming bandwidth. Separate material tests cover mip generation, color space and shared image storage.

At this viewpoint the count falls from 244,638 to 60,782 triangles. The first proxy version removed entire islands and three buildings per island. It also shrank the fitted shadow volume, moving unrelated receivers across cascade boundaries. The revised coverage restores the sampled rock patch exactly on DX12 and within one code of the DX12 reference on Vulkan. Trees and rocks are still simplified. The second pair isolates sharing of identical proxy assets at the same texture limit. Placements retain independent transforms and components. Residency budgets are conservative per placement. They exclude temporary CPU decoding and driver memory.

The streaming, follow camera and exploration comparisons report medians of five day runs and three landing runs. Builds overlapped parts of the measurements and the DX12 day baseline varied from 275 to 413 FPS. Treat these CPU-sensitive throughput figures as observations, not isolated speedups. Sharing cuts the device memory used by repeated islands compared with separate placements. Streaming itself did not consistently raise DX12 FPS.

| Capture | API | FPS | GPU ms | MiB | RGB mean / max | Motion | >16 (%) |
|---|---|---:|---:|---:|---:|---:|---:|
| Whole vs streamed | DX12 | 394.7 → 354.4 | 2.3122 → 2.2487 | 494.20 → 494.24 | 0.02653 / 68 | 6.16431 → 6.16218 | 11.9312 → 11.9274 |
| Whole vs streamed | Vulkan | 358.9 → 393.4 | 2.4402 → 2.3580 | 464.64 → 466.52 | 0.02651 / 68 | 6.16415 → 6.16196 | 11.9309 → 11.9270 |
| Separate vs shared assets | DX12 | 257.4 → 354.4 | 2.4443 → 2.2487 | 525.04 → 494.24 | 0.00000 / 0 | 6.16218 → 6.16218 | 11.9274 → 11.9274 |
| Separate vs shared assets | Vulkan | 331.6 → 393.4 | 2.5913 → 2.3580 | 522.77 → 466.52 | 0.00000 / 0 | 6.16196 → 6.16196 | 11.9270 → 11.9270 |

## 8b. Follow camera and shadow focus

The previous distribution placed the deck near a cascade transition. Extending only the first split to cover the 12.8 m follow distance before blending keeps later cuts fixed. The request can use at most half the next interval. It is disabled by default outside this scene. This changes shadow sampling. The TAA mode and atlas budget remain the same. Across columns 828–898 of the stationary deck, mean width between red codes 199 and 137 fell from 3.11 to 0.87 px on both APIs. The earlier incomplete skyline gave 1.16 px. Over 16 frames, the 95th percentile change in the interpolated red 168 crossing after subtracting each frame pair’s median movement fell from 0.112 px (DX12) and 0.110 px (Vulkan) on the incomplete skyline to 0.094 px on both. This is a local measurement. It does not measure global flicker.

| Capture | API | FPS | GPU ms | MiB | RGB mean / max | Motion | >16 (%) |
|---|---|---:|---:|---:|---:|---:|---:|
| Follow target | DX12 | 413.4 → 330.0 | 2.2497 → 2.2139 | 493.24 → 494.56 | 0.04812 / 124 | 6.16218 → 6.14355 | 11.9274 → 11.8963 |
| Follow target | Vulkan | 386.0 → 380.6 | 2.3809 → 2.3430 | 466.52 → 466.52 | 0.04812 / 124 | 6.16196 → 6.14333 | 11.9270 → 11.8959 |
| Ashore at night | DX12 | 265.8 → 243.0 | 3.5860 → 3.5451 | 494.24 → 494.56 | 0.02938 / 111 | 3.75538 → 3.75273 | 6.7219 → 6.7230 |
| Ashore at night | Vulkan | 246.9 → 246.0 | 3.9826 → 3.8537 | 466.52 → 466.52 | 0.02938 / 111 | 3.75538 → 3.75274 | 6.7219 → 6.7230 |

## 9. Breakwater exploration

Breakwater Play before and after the exploration plugin. The first comparison uses a matched daylight view with an idle boat. For the second, drive for 125 ticks, send E, T and B, wait for the weather transition, then use the same 16-tick input. The old game stays aboard in daylight and the new game goes ashore at night. This is a gameplay comparison with different views and lighting. Its color and motion deltas do not measure a rendering regression. Timing uses the same game viewport protocol as section 8, excluding the 2D HUD. The Studio captures cover the HUD and graphics menu separately. The route to the beacon originally ran through tree crowns. Both mesh levels now reserve a trail for the character and camera. The final harbor reports 58,502 triangles. Comparing the final captures between APIs, 124 pixels differed by at least three codes during the day, and none in the landing view. The maximum channel differences were 67 and 2 respectively.

| Capture | API | FPS | GPU ms | MiB | RGB mean / max | Motion | >16 (%) |
|---|---|---:|---:|---:|---:|---:|---:|
| Explore plugin | DX12 | 354.4 → 413.4 | 2.2487 → 2.2497 | 494.24 → 493.24 | 0.00000 / 0 | 6.16218 → 6.16218 | 11.9274 → 11.9274 |
| Explore plugin | Vulkan | 393.4 → 386.0 | 2.3580 → 2.3809 | 466.52 → 466.52 | 0.00000 / 0 | 6.16196 → 6.16196 | 11.9270 → 11.9270 |
| Same inputs, different views | DX12 | 258.8 → 265.8 | 3.3812 → 3.5860 | 494.56 → 494.24 | 69.37070 / 234 | 1.24986 → 3.75538 | 0.8315 → 6.7219 |
| Same inputs, different views | Vulkan | 277.5 → 246.9 | 3.5216 → 3.9826 | 466.52 → 466.52 | 69.37067 / 234 | 1.24984 → 3.75538 | 0.8315 → 6.7219 |
| Clear trail, daytime | DX12 | 330.0 → 335.5 | 2.2139 → 2.2026 | 494.56 → 494.47 | 0.16990 / 134 | 6.14355 → 6.14883 | 11.8963 → 11.9065 |
| Clear trail, daytime | Vulkan | 380.6 → 382.8 | 2.3430 → 2.3024 | 466.52 → 466.52 | 0.16990 / 134 | 6.14333 → 6.14860 | 11.8959 → 11.9061 |
| Clear trail, night | DX12 | 243.0 → 245.3 | 3.5451 → 3.5195 | 494.56 → 493.15 | 0.08191 / 31 | 3.75273 → 3.75209 | 6.7230 → 6.7229 |
| Clear trail, night | Vulkan | 246.0 → 254.6 | 3.8537 → 3.8218 | 466.52 → 466.52 | 0.08191 / 31 | 3.75274 → 3.75209 | 6.7230 → 6.7228 |
| Original vs before hysteresis | DX12 | 394.7 → 335.5 | 2.3122 → 2.2026 | 494.20 → 494.47 | 0.24391 / 134 | 6.16431 → 6.14883 | 11.9312 → 11.9065 |
| Original vs before hysteresis | Vulkan | 358.9 → 382.8 | 2.4402 → 2.3024 | 464.64 → 466.52 | 0.24389 / 134 | 6.16415 → 6.14860 | 11.9309 → 11.9061 |


## 9b. Shadow page stability on the harbor approach

One 17 × 14 px region of the wall under the eaves at (675, 208) flashed even with 2×2 supersampling. In a DX12 replay with identical image bytes, fine page 32 received 4,091, 4,117 and 4,079 samples on frames 10 through 12. Sorting by the highest set bit promoted it for one frame at 4,096 and displaced page 20. Retain the previous bucket within 1/16 of either side of a boundary. Empty, newly visible and large demand changes still take effect immediately. The page budget and all comparison filters are unchanged. This fixes demand oscillation at the priority threshold. Large changes in visibility can still switch between the parent and a child.

With the original high preset, the mean absolute red change on frames 11 and 12 in that patch was 34.36/255. Disabling TAA alone yielded 3.08. Keeping TAA and disabling virtual pages yielded 0.67. After hysteresis it measured 1.45 on both backends. The number of pixels changing by at least 20 codes fell from 217 to zero. The wall now retains the coarser level for those frames. The finer 8,192 atlas can still show a different light distribution.

Two other effects remain visible. For the narrow wall edges at x=984–1002, y=175–259, track the centroid of the red deficit below 172 each row. The DX12 mean absolute horizontal shift across consecutive frames was 0.462 px with TAA, 0.457 without shadows, 0.072 without AA and 0.061 with 4× MSAA. This includes actual camera motion. Different depths can share one material and object ID, and the current TAA coverage test is sensitive to it. At the pier the geometry has 4 cm gaps on an 82 cm pitch. Over x=905–1014, y=345–359 the red difference from frames 12 to 13 was 2.10 with TAA, 19.50 without AA and 5.79 with 4× MSAA. The middle of one joint changed from 214 to 223 even with shadows disabled. These are separate sampling limitations.

The first two pairs below use the same world, camera and settings across seven alternating DX12 runs and three Vulkan runs per configuration. The last pair also replays the original whole-scene build. These final pairs were run after the builds completed. DX12 throughput varied more than Vulkan, prompting four additional repetitions. All runs are included in the median. Still frames and the night sequence matched exactly. The daylight sequence changed only on frames 11–15 with a maximum channel difference of 95/255, including the TAA history of the changed shadow.

| Capture | API | FPS | GPU ms | MiB | RGB mean / max | Motion | >16 (%) |
|---|---|---:|---:|---:|---:|---:|---:|
| Priority hysteresis | DX12 | 422.2 → 408.1 | 2.1770 → 2.1934 | 494.15 → 494.15 | 0.00000 / 0 | 6.14883 → 6.14242 | 11.9065 → 11.8950 |
| Priority hysteresis | Vulkan | 399.3 → 413.8 | 2.3063 → 2.2917 | 466.52 → 466.52 | 0.00000 / 0 | 6.14860 → 6.14220 | 11.9061 → 11.8946 |
| Night landing | DX12 | 272.4 → 256.6 | 3.5031 → 3.5062 | 494.15 → 494.47 | 0.00000 / 0 | 3.75209 → 3.75209 | 6.7229 → 6.7229 |
| Night landing | Vulkan | 255.0 → 254.7 | 3.8674 → 3.8912 | 466.52 → 466.52 | 0.00000 / 0 | 3.75209 → 3.75209 | 6.7228 → 6.7228 |
| Whole scene vs complete build | DX12 | 399.3 → 408.1 | 2.3286 → 2.1934 | 494.20 → 494.15 | 0.24391 / 134 | 6.16431 → 6.14242 | 11.9312 → 11.8950 |
| Whole scene vs complete build | Vulkan | 393.3 → 413.8 | 2.4365 → 2.2917 | 464.64 → 466.52 | 0.24389 / 134 | 6.16415 → 6.14220 | 11.9309 → 11.8946 |
