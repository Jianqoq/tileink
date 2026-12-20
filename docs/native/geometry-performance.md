# Native PBR and virtual geometry performance

> Historical results from before 3D lighting was removed. For the current rendering behavior and tests, see [surface materials](surface-materials.md).

## Reading these numbers

Measured on a GeForce RTX 4090, driver 610.88, Windows x64, release builds. These are application render rates without a presentation limit. They include Studio scene updates, submission and draining the final frame. File import, warmup, PNG readback, editor widgets and swapchain presentation are excluded. GPU times are medians of the last 120 queue measurements. CPU work, driver scheduling and queue overlap also affect elapsed time. Compare rows within the same backend and workload.

The Tidewatch study uses 2,386,179 source triangles with its textured ship, cliffs, cascaded shadows, atmosphere and moving ocean. Output is 1920 × 1080. Camera center is (1.6, 12.4, 0), radius 48, distance 49, pitch −0.09 radians and yaw 0.98 + 0.001 × frame. Advance ocean time by 1/60 s per frame, reset history for each mode, warm up frames −32 through −1 and time frames 0 through 179. The raster run has no ray effects. NRD and RR runs enable hardware shadow, reflection and diffuse queries. RR uses the Auto model. The native raster and NRD baselines use TAA.

### Tidewatch, cumulative changes

| Stage | DX12 raster FPS | DX12 NRD FPS | DX12 RR FPS | Vulkan raster FPS | Vulkan NRD FPS | Vulkan RR FPS |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Original | 37.50 | 36.59 | 19.86 | 40.51 | 41.77 | 22.99 |
| MRT | 36.48 | 37.52 | 37.26 | 39.27 | 41.61 | 41.86 |
| PBR sampling | 71.80 | 72.06 | 65.32 | 72.85 | 74.81 | 67.95 |
| GPU meshlet selection and Hi-Z, 1 px | 97.34 | 96.73 | 84.28 | 95.04 | 97.42 | 83.78 |
| DLSS SR Quality | 129.16 | 117.66 | 117.71 | 127.53 | 131.70 | 120.66 |
| Compressed paging and visibility feedback | 128.08 | 126.87 | 114.84 | 127.95 | 128.50 | 120.08 |

Each comparison below uses RGB mean absolute error on the last frame, in 8-bit code values relative to the preceding row. These differences measure change from the baseline. They cannot establish ground-truth image quality or motion stability.

| Change | Raster, DX12 / Vulkan | NRD, DX12 / Vulkan | RR, DX12 / Vulkan | Largest channel change across modes |
| --- | ---: | ---: | ---: | ---: |
| MRT | 0 / 0 | 0.00156 / 0.00126 | 0.21146 / 0.20985 | 31 |
| PBR sampling | 0 / 0 | 0.00768 / 0.00717 | 0 / 0 | 49 |
| GPU meshlets | 0.25496 / 0.25502 | 0.26702 / 0.26684 | 0.49495 / 0.50302 | 163 |
| SR Quality | 3.37867 / 3.37887 | 3.33271 / 3.33307 | 2.20434 / 2.20525 | 181 |
| Compressed paging and visibility feedback | 0.01796 / 0.01813 | 0.02019 / 0.02014 | 0 / 0 | 23 |

- RR writes the normal and both FP16 albedo targets in one hardware pass. The three original median pass durations summed to 28.77 ms on DX12 and 24.63 ms on Vulkan. The new single pass took 6.04 ms and 5.14 ms respectively. Raster and NRD do not use this pass. Their measured rates varied slightly, including a small decline for raster.
- PBR now computes mip addresses once per footprint and wraps rows and columns once per bilinear sample. Unsigned arithmetic preserves negative repeat and mirrored UVs on both shader compilers. Opaque normal-only draws skip unused maps.
- Simplified surfaces can lie inside the exact ray mesh. For simplified draws, a nearby primary hit on the original mesh anchors secondary rays to prevent visible self-intersections. A regression places an independent blocker farther away.
- DLSS Super Resolution changes sampling density. Check thin rigging, flags, the cliff edge and the moving water before choosing it. Enabling SR and RR together uses one NGX reconstruction. The optional SDKs stay outside the repository.

Paging limits data movement under memory pressure. On the warm ship run the change ranged from −2.5% to +7.8% in elapsed throughput. These small differences include run-to-run variability. The first paging stage also includes coverage restoration at reconstructed edges. Its RR captures matched the previous row pixel for pixel.

## Million-triangle workload, first paging implementation

Isolate Tidewatch's `coastal_cliff_04` primitive at identity. It has 789,032 vertices and 1,537,926 triangles. For the overlap case add a second instance 21 units behind it along negative Z, giving 3,075,852 source triangles. Use the fitted center and radius, pitch 0.14 radians, native 1080p TAA, sky on, shadows, rays and ocean off. For near, far and orbit use distances 0.56, 3.0 and 1.2 times the radius. Set yaw to (frame − 72) × 0.001 radians for the slow views and (frame − 72) × 0.047 radians for orbit. Warm up 48 frames, then time 144 frames. Compare original geometry against 1 px with identical material and camera settings. The overlap case measures the combined effect of the hierarchy and culling, including the depth pass.

| Workload | DX12 FPS, original → paged | DX12 GPU ms | Vulkan FPS, original → paged | Vulkan GPU ms | RGB mean error, DX12 / Vulkan |
| --- | ---: | ---: | ---: | ---: | ---: |
| Near | 155.26 → 186.34 | 6.35 → 5.31 | 152.71 → 174.11 | 6.52 → 5.75 | 0.067 / 0.067 |
| Far | 315.10 → 384.87 | 1.74 → 1.20 | 498.00 → 656.44 | 1.85 → 1.39 | 0.100 / 0.100 |
| Fast orbit | 181.64 → 274.76 | 5.53 → 3.23 | 181.26 → 283.22 | 5.70 → 3.51 | 0.145 / 0.145 |
| Overlap | 174.13 → 212.40 | 5.53 → 4.46 | 169.51 → 191.27 | 5.76 → 5.22 | 0.007 / 0.007 |

The first paging implementation discarded refinements after eight requests. A DX12 orbit uploaded 95.3 MB during measurement and dropped from 189.88 to 144.72 FPS. Keeping reusable pages until the budget is needed reduced uploads to 4.0–6.0 MB in two repeats and raised the paged rate to 251–275 FPS. The far view showed run-to-run CPU variation, including one 302 → 299 FPS result despite lower GPU time. The compressed cliff store occupied 47.05 MB. The last orbit frame held 130.60 MB of uncompressed GPU pages in addition to original geometry. There is a startup cost. The isolated study took 5.58–5.96 s to open and another 8.47–8.53 s to render and drain its first frame, including hierarchy preparation, texture preparation and pipeline work. These are total startup timings, not isolated page-construction times.

### Far-view detail

The cliff occupies about 4% of the far frame. A full-frame mean of 0.10/255 at 1 px hides much larger local changes. For the following separate run, compare against the original using the same far camera and frame count. Estimate the silhouette in the rectangle [550,1390) × [464,616) by excluding unchanged pixels within one code value of the flat background sampled at (0,540). This includes roughly 81,400 pixels. Count a pixel once when the maximum change of any channel reaches 10. GPU timings are medians in milliseconds. The finest two diagnostic settings were only measured on Vulkan.

| Error setting | DX12 GPU ms | Vulkan GPU ms | Mean RGB error in cliff, DX12 / Vulkan | Pixels changing by ≥ 10, DX12 / Vulkan |
| --- | ---: | ---: | ---: | ---: |
| Original | 1.711 | 1.826 | 0 / 0 | 0 / 0 |
| 0.000001 px | — | 2.714 | — / 0.046 | — / 41 |
| 0.05 px | — | 2.721 | — / 0.046 | — / 41 |
| 0.25 px | 1.327 | 1.569 | 1.880 / 1.880 | 2,145 / 2,147 |
| 0.5 px | 1.292 | 1.537 | 1.956 / 1.956 | 2,278 / 2,278 |
| 1 px | 1.180 | 1.399 | 2.540 / 2.539 | 5,036 / 5,037 |

At 1 px, 36,288 pixels on DX12 differ by at least three code values. Of those, 34,700 have no background pixel in a 7 × 7 neighborhood. The main change is inside the surface. Vulkan with near-zero error keeps the paged draw and culling path active and sharply reduces the differences, at a higher cost than the original full mesh. This implicates the choice of simplified geometry. The test does not isolate normals, texture gradients or the partitioning algorithm from one another. The close results at 0.25 and 0.5 px reflect discrete available levels. For this camera 0.5 px is a useful compromise. Zero gives the most faithful result.

The first version used position-only reduction and fixed groups of consecutive pages. For an intermediate DX12 pass we added normal, tangent, color and UV weights without changing that grouping. The far mean dropped from 2.540 to 2.498 while the median GPU time changed from 1.201 to 1.215 ms. That experiment motivated joint changes to grouping, collapse costs and level spacing. The comparison below measures the combined change.

## Cross-level regrouping, before vertex sharing

The hierarchy builder uses meshoptimizer Flex on the input and Spatial on each reduced group. It gives the partitioner one graph key per undirected boundary edge, plus edge midpoint positions. A shared vertex alone supplies no adjacency weight. Position welding is confined to partitioning. The actual vertices, seams and shading attributes remain separate. Partitioning restarts across the entire surviving frontier at each step. Pieces from one simplification can now be stored in several coarser groups. This creates a directed acyclic graph.

Groups target half the triangles, with the exterior locked. The reduction metric includes normals, tangent and handedness, vertex RGBA and four UV sets. Constant channels have zero weight. Each UV set shares one scale between U and V so repeated coordinates cannot dominate the other channels. Nearly collinear faces can reverse orientation in single precision. The builder attempts a local interior diagonal flip only when it can preserve the boundary and winding, otherwise the group stays available as a root. The LOD metric is an estimate. A high-frequency texture can still change between levels.

Each meshlet can have up to 128 vertices and 128 triangles. The partitioner targets 40 meshlets per group. The attribute weights are 0.08 for normal and tangent components and 0.25 for tangent handedness and RGBA components. For a UV pair the weight is 0.5 divided by the larger component span, with a minimum divisor of 0.125. The effective weights are local heuristics. They help the simplifier choose collapses without sampling textures. Object-space errors accumulate along the longest incoming path and include the residual reported by the simplifier.

### Matched 1 px comparison

The arrows compare fixed groups with cross-level regrouping on the same workload. Each error is for the new implementation against the original mesh. See the first paging table for the previous errors. The new run sweeps the thresholds in ascending order for each view. History resets between measurements but earlier views can leave pages resident.

| View | DX12 FPS | DX12 GPU ms | Vulkan FPS | Vulkan GPU ms | Full-frame RGB mean error, DX12 / Vulkan |
| --- | ---: | ---: | ---: | ---: | ---: |
| Near | 186.34 → 198.95 | 5.314 → 4.914 | 174.11 → 184.09 | 5.748 → 5.364 | 0.00163 / 0.00160 |
| Far | 384.87 → 376.17 | 1.201 → 1.388 | 656.44 → 605.13 | 1.390 → 1.580 | 0.06280 / 0.06280 |
| Fast orbit | 274.76 → 238.50 | 3.232 → 3.843 | 283.22 → 235.60 | 3.513 → 4.198 | 0.04535 / 0.04534 |
| Overlap | 212.40 → 215.80 | 4.464 → 4.512 | 191.27 → 203.97 | 5.222 → 4.833 | 0.00090 / 0.00091 |

Using the entire frame understates the differences in the far view. On the cliff itself the mean fell from about 2.54 to 1.60. The largest channel error there fell from 61 to 43. Pixels differing by at least 10 fell by 71% on both backends. Local errors remain. In the near view the worst pixel rose from 41 to 94 on DX12 and 95 on Vulkan even though fewer than 170 pixels differed by three or more. The orbit still reached 126. These are end frames. The study does not establish temporal stability.

### Choosing a threshold

| Camera | Error (px) | DX12 FPS | DX12 GPU ms | Vulkan FPS | Vulkan GPU ms | Far foreground RGB mean error (DX12 / Vulkan) | Far pixels ≥ 10 (DX12 / Vulkan) |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Far | 0 | 354.41 | 1.718 | 530.42 | 1.836 | 0 / 0 | 0 / 0 |
| Far | 1 | 376.17 | 1.388 | 605.13 | 1.580 | 1.59950 / 1.59971 | 1,446 / 1,446 |
| Far | 1.5 | 363.47 | 1.300 | 645.77 | 1.492 | 1.982 / 1.982 | 2,873 / 2,877 |
| Far | 2 | 398.72 | 1.163 | 719.04 | 1.329 | 2.598 / 2.598 | 5,242 / 5,249 |
| Fast orbit | 0 | 194.09 | 5.255 | 190.40 | 5.383 | — | — |
| Fast orbit | 1 | 238.50 | 3.843 | 235.60 | 4.198 | — | — |
| Fast orbit | 1.5 | 274.98 | 3.554 | 254.83 | 3.911 | — | — |
| Fast orbit | 2 | 273.34 | 3.366 | 270.98 | 3.700 | — | — |

For this asset, 1 px prioritizes detail. At 1.5 px the far GPU time is about 0.10 ms above the old 1 px result and the count of pixels with a channel error of at least 10 is about 43% lower. At 2 px the far GPU time beats the old 1 px result, with slightly more large color changes. CPU and queue overhead can obscure small gains in GPU time. In particular, DX12 elapsed FPS does not increase monotonically. An earlier Vulkan orbit taken during compilation measured 107.74 FPS with a 4.515 ms median GPU time. The tables use the repeat after the builds finished.

The compressed store grew from 47.05 to 66.64 MB. The last 1 px orbit frame held 180.61 MB of GPU pages on DX12 and 180.20 MB on Vulkan, up from 130.60 MB. Earlier thresholds can affect cache occupancy. The solo load and first frame took about 5.39 s and 8.39–8.58 s. The 0 px captures matched the earlier original-mesh captures pixel for pixel on both backends and all four views. Across two runs of the new 1 px implementation, the far and orbit captures matched exactly. At most 28 pixels differed by a single code value in the close views. The last close frames still had three pending or unavailable refinements for the single cliff and 32 for the overlap. These measurements include the cost and appearance of fallback geometry.

### Tidewatch with cross-level regrouping

With SR Quality and 1 px, the same ship run costs more GPU time across all three modes. Arrows compare the first paged implementation with the new one. RGB mean change compares the two implementations directly. The ship comparison has no exact-mesh reference at these settings. Two runs of the new implementation matched exactly for RR. For raster and NRD the repeat changed mean RGB by at most 0.02045 and the worst single channel by 23. Treat small differences as potentially sensitive to run timing.

| Mode | DX12 FPS | DX12 GPU ms | Vulkan FPS | Vulkan GPU ms | RGB mean change, DX12 / Vulkan | Peak, DX12 / Vulkan |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Raster | 128.08 → 120.69 | 7.632 → 8.056 | 127.95 → 120.07 | 7.754 → 8.219 | 0.37951 / 0.37964 | 128 / 129 |
| NRD | 126.87 → 120.65 | 7.681 → 8.046 | 128.50 → 122.80 | 7.715 → 8.012 | 0.35333 / 0.35310 | 96 / 96 |
| RR | 114.84 → 112.01 | 8.363 → 8.679 | 120.08 → 113.93 | 8.242 → 8.644 | 0.50672 / 0.50824 | 123 / 120 |

## Shared vertices, sparse traversal and GPU draw pairing

The initial implementation duplicated 88 bytes of vertex data per page-local vertex, even though the exact mesh remained resident. The new pages reuse the original vertex stream. A sparse work queue replaces two full node scans for each visible instance. Adjacent meshlets can share a single ordered draw after independent culling. This reduces the extra storage and the number of arguments without changing the LOD thresholds.

The comparison starts with the preceding cross-level implementation at 1 px. The cliff uses native TAA and the ship uses SR Quality as above. FPS includes application work and submission, without presentation. Each time is a whole-frame GPU median. The last two columns use the final measured DX12 frame. Argument counts cover one virtual camera pass before rejection. They include zero-count commands. They do not equal driver API call counts.

| Workload | DX12 FPS | DX12 GPU ms | Vulkan FPS | Vulkan GPU ms | Meshlets → arguments | DX12 page MB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Cliff near | 198.95 → 194.31 | 4.914 → 4.938 | 184.09 → 183.17 | 5.364 → 5.252 | 7403 → 3792 | 122.30 → 24.28 |
| Cliff far | 376.17 → 365.78 | 1.388 → 1.420 | 605.13 → 607.22 | 1.580 → 1.525 | 3169 → 1683 | 125.69 → 24.94 |
| Cliff fast orbit | 238.50 → 243.69 | 3.843 → 3.985 | 235.60 → 237.53 | 4.198 → 4.186 | 7423 → 3882 | 180.61 → 36.03 |
| Overlapping cliffs | 215.80 → 210.45 | 4.512 → 4.504 | 203.97 → 196.63 | 4.833 → 4.974 | 13479 → 6964 | 155.61 → 25.99 |
| Ship raster | 120.69 → 114.59 | 8.056 → 8.505 | 120.07 → 116.44 | 8.219 → 8.265 | 9906 → 5225 | 158.25 → 28.34 |
| Ship NRD | 120.65 → 114.53 | 8.046 → 8.456 | 122.80 → 119.59 | 8.012 → 8.198 | 9906 → 5225 | 159.14 → 28.53 |
| Ship RR | 112.01 → 106.48 | 8.679 → 9.162 | 113.93 → 104.93 | 8.644 → 9.355 | 9906 → 5225 | 159.38 → 28.58 |

The compressed cliff store shrank from 66.64 to 11.52 MB. The ship store shrank from 108.39 to 21.51 MB. These are decimal MB of compressed indices across all levels compared with the previous vertex-plus-index pages. The resident column measures additional GPU page payload only. It excludes the original mesh, the depth hierarchy, other attachments, textures, staging, allocator overhead and retired buffers. At 1080p, the second Hi-Z reduction adds 2,720 bytes per pyramid. A frame can build more than one pyramid.

### Consecutive ship runs

The ship repeat ran slower than the earlier measurements on both backends. To check how much of this difference persisted in the same session, we ran the prior and current binaries consecutively using identical inputs on each backend. These are separate runs from the table above.

| Ship mode | DX12 FPS | DX12 GPU ms | Vulkan FPS | Vulkan GPU ms |
| --- | ---: | ---: | ---: | ---: |
| Raster | 117.86 → 114.92 | 8.327 → 8.295 | 114.21 → 116.74 | 8.645 → 8.451 |
| NRD | 117.22 → 115.75 | 8.350 → 8.295 | 115.51 → 119.32 | 8.604 → 8.286 |
| RR | 110.06 → 106.26 | 8.759 → 9.137 | 110.98 → 113.62 | 8.751 → 8.555 |

The large reduction in the number of commands does not translate to a proportional change in frame rate. The number of shaded pixels is essentially unchanged. Shared vertices can also change fetch locality. In the paired run the three Vulkan modes improved by 2.2–3.3%. On DX12 they declined by 1.3–3.5%, with the largest drop in RR. GPU medians for DX12 raster and NRD improved slightly while DX12 RR increased by 0.378 ms.

Reversing the order on DX12 gave the following results, still written as old → new. We ran the updated binary first. The average column gives equal weight to both run orders.

| Mode | DX12 FPS | DX12 GPU ms | Mean FPS over both orders |
| --- | ---: | ---: | ---: |
| Raster | 115.54 → 115.20 | 8.478 → 8.421 | 116.70 → 115.06 |
| NRD | 115.27 → 115.47 | 8.403 → 8.415 | 116.25 → 115.61 |
| RR | 107.44 → 106.35 | 9.062 → 9.060 | 108.75 → 106.31 |

The direction and magnitude of small changes depend on run order. RR elapsed FPS was lower in both DX12 comparisons, though the second GPU median was nearly unchanged. The benefit measured consistently here is smaller page storage and fewer indirect arguments. No quality threshold or default was relaxed to produce the numbers.

### Image checks

We recorded comparison images separately from the timed repeat. We checked the four cliff cameras at 0, 1, 1.5 and 2 px on both backends. Of 32 before/after pairs, 31 matched pixel for pixel. The DX12 overlapping cliffs at 1 px differed at 27 pixels, by one code value. At 1 px the far cliff still has 1,446 pixels with channel error of at least 10 against the original mesh. The previous grouping improvement is preserved.

On the ship, RR matched exactly on both backends. Raster matched on DX12 and changed by 0.01759 on average on Vulkan, with a peak of 13. NRD mean differences were 0.01875 on DX12 and 0.02028 on Vulkan, with peaks of 19 and 13 respectively. These differences are comparable to the repeat variation observed before changing page storage. End frames alone cannot prove stability throughout a camera turn.

## Runtime contract

On DX12 and Vulkan create a rigid `Mesh::virtualized` and set `pbr::Scene::max_error_pixels` above zero. The Bevy adapter builds this representation for rigid meshes with at least 8,192 triangles. The Studio control is **LOD error (px)**. Zero selects original geometry. The threshold is applied at the internal render size, so lowering resolution can select coarser geometry. A simplification error is an estimate and cannot bound per-pixel shading changes.

1. Build meshlets with meshoptimizer, group them into pages, simplify groups with open borders locked, and accumulate the error in object space. The simplifier retains source vertex IDs. Each independently compressed page holds only indices in their exact order. This preserves winding and the provoking vertex. All levels reference the same full-precision vertex stream as the original mesh.
2. Spill compressed stores of at least 4 MiB to private temporary files when available. Keep smaller stores in memory. Roots are synchronous. Workers read and decode child pages, then the device owner uploads their index buffers. A page can be the first draw to stage the shared vertex stream. Failed recordings return pending uploads for retry. A page referenced by a submitted frame stays alive through retirement. Stores are rebuilt on import.
3. The CPU starts at the roots and queues a child only after all its parents have admitted refinement. Scratch space is reused across instances, with partial arrivals cleared between views. GPU work resolves the transition band with shared parent metrics, rejects invisible meshlets and writes indirect draw arguments. A pair of adjacent meshlets in one span fits one indexed argument. Both bounds are tested independently. A missing second meshlet, one visible half and two hidden halves all preserve source ordering. A refinement is eligible only when all of its coarser consumers participate. Every piece uses the same error, bounds and residency decision. Missing refinements retain all their coarse pieces.
4. Eligible single-sample camera passes reduce current-frame depth into 4×4 and 16×16 cells. For targets wider or taller than 64 pixels a second dispatch adds 64×64 and 256×256 cells. A query picks the finest level spanning at most four cells per axis. A hole or padded pixel contributes far depth. Bounds crossing the near plane or exceeding the last level stay visible.
5. A hidden intermediate piece can lead to visible geometry through another consumer. Intermediate dependencies therefore use conservative bounds. GPU visibility bits for pending leaf refinements travel back with normal submission retirement. There is no separate feedback fence. Three ticks without a receipt allow a conservative request even after an earlier occluded result. Deadlines expire unused read reservations without scanning the entire hierarchy each frame. Eviction under pressure can still scan the cache. The child cache reserves queued reads against the per-mesh budget, default 256 MiB. Use `Mesh::virtualized_with_budget` to tune it. Active roots, in-flight retired buffers, staging, exact geometry, textures and SDK allocations are additional. A zero budget retains the roots.
6. Inspect `SceneStats` for candidate meshlets, per-pass indexed arguments (`meshlet_commands`), camera pages, compressed bytes, resident bytes, upload bytes, pending refinements and consumed visibility feedback. Counts are pre-rejection upper bounds. Byte counters measure payloads and exclude allocator padding, driver heaps and in-flight copies. A shared mesh is charged once per submitted scene.

The default path uses indexed hardware rasterization and keeps the original vertex stream. The measurements above apply to that configuration.

## GPU traversal and visibility resolve

On DX12 or Vulkan, call `Mesh::streamed(ctx, vertices, indices, attributes, child_bytes)`. For Bevy, Tileink Runtime or Studio, enable the Cargo feature `streamed-geometry`. The importer uses this option for rigid primitives with at least 8,192 triangles. Smaller or animated primitives keep the usual geometry. Choose positive LOD error and single-sample rasterization. TAA is compatible. A zero error requests exact topology. Check `SceneStats::streamed_instances` for the number of participating instances.

* At import, Tileink partitions the same hierarchy as the indexed path. Each page contains local triangle links and all referenced attributes. The source vertex and index streams are retained as lossless compressed CPU blocks. The camera needs no permanent full-resolution vertex or index buffer. Exact draws acquire a shared temporary GPU upload through a weak handle. The upload can survive multiple frames when users overlap. A later exact draw can require another decode and upload. The host model and ray acceleration structures have their own lifetimes.
* Immutable hierarchy data and cluster descriptors transfer once per device mesh. Each instance gets independent cuts. The GPU traverses every level from roots to leaves, checks projected error, view bounds and all incoming parent links, then writes page requests. A missing refinement leaves all its coarser pieces in place. Queue retirement feeds requests back to the CPU, which ranks them by last positive demand, prioritizes coarser pages on ties and decodes at most 64 new child pages per frame. Slots are shared across instances. Roots are pinned. An unaccepted command list invalidates its speculative assignments. A zero child budget still displays the roots.
* Compute rasterization tests one microtriangle per lane. Larger projected boxes share a workgroup. Coverage uses snapped endpoints on a 1/256 pixel grid and a top-left rule. Eye-plane intersections use homogeneous edge functions. One pass takes the minimum positive depth and another resolves equal-depth candidates by their current instance and page addresses. Page reassignment may change exact coplanar ties. This design uses 32-bit atomics.
* The visibility image stores a split 32-bit triangle address and depth. A proxy draw per instance discards pixels owned by other instances. The fragment stage reconstructs perspective-correct weights, normal and tangent frames, four UV sets, vertex color and analytic map gradients before evaluating the existing PBR material. The same result feeds depth, IDs, opaque shading, motion and reconstruction guides. The hardware depth test still combines these draws with ordinary meshes.
* This version dispatches work for every node and cluster. It does not yet compact a GPU work queue or reuse the indexed path's Hi-Z rejection. Large triangles also go through compute. Resolving a full-screen proxy per instance and maintaining a copy of shared vertices in each page can be expensive. Shadow maps, planar and refraction sources, masked or transparent materials, MSAA, deformed meshes and draws exceeding the visibility address range use regular geometry. Ray queries retain their own exact geometry. CPU page decompression and transfer recording still cost time.

### Measured trade-offs

Same cliff workload, 1 px threshold and native 1080p TAA as above. Water, shadows and ray effects were disabled. Each camera warmed up for 48 frames and ran for 144 timed frames. The baseline is the previous indexed run. The new run used a 160 MiB child budget. Frame rates include CPU and driver overhead. Some compilations overlapped this first series.

| View | DX12 FPS | DX12 GPU ms | Vulkan FPS | Vulkan GPU ms | RGB MAE DX12 / Vulkan (0–255) |
| --- | ---: | ---: | ---: | ---: | ---: |
| Near | 194.31 → 230.01 | 4.938 → 2.404 | 183.17 → 325.25 | 5.252 → 2.896 | 0.3143 / 0.3133 |
| Far | 365.78 → 245.48 | 1.420 → 0.676 | 607.22 → 640.87 | 1.525 → 0.764 | 0.0080 / 0.0076 |
| Fast orbit | 243.69 → 208.47 | 3.985 → 1.455 | 237.53 → 495.65 | 4.186 → 1.698 | 0.0315 / 0.0315 |
| Overlap | 210.45 → 212.29 | 4.504 → 2.910 | 196.63 → 281.98 | 4.974 → 3.494 | 0.6643 / 0.6623 |

The near image with a preliminary 48 MiB cache had 1.9644/255 mean absolute RGB error on DX12. Increasing the budget and fixing shared-edge coverage reduced it to 0.3143/255. The peak channel difference across the new images and the indexed baseline was 140/255. Backend-to-backend RGB MAE ranged from 0.0065 to 0.0085 with a peak channel difference of 132/255. These comparisons cover the final frame at each camera position.

The cliff has 611 groups. The new allocation holds 295 slots and uses 169.59 MB including persistent metadata. Its compressed CPU pages use 148.86 MB plus compressed exact geometry. The temporary winner buffer and visibility image add 24 bytes per pixel, or 49.77 MB at 1080p. Indexed paging used 24–36 MB plus permanent source geometry. These counters have different scopes. Dropping the permanent exact GPU allocation does not guarantee a smaller total footprint. The new mode remains opt-in.

### Consecutive replay after all builds and tests finished

Each backend ran the indexed binary first and then the streamed binary, with the same 1 px threshold and camera motion. These wall rates include the scene update, recording, submission and drain. The shorter device timings for the far DX12 view did not improve its wall rate. The timing data cannot isolate the cause in the host or driver.

| View | DX12 FPS | DX12 GPU ms | Vulkan FPS | Vulkan GPU ms |
| --- | ---: | ---: | ---: | ---: |
| Near | 187.84 → 234.72 | 5.052 → 2.455 | 179.55 → 310.94 | 5.555 → 2.903 |
| Far | 350.63 → 260.32 | 1.437 → 0.691 | 601.72 → 706.87 | 1.530 → 0.764 |
| Fast orbit | 233.41 → 241.50 | 4.215 → 1.488 | 236.62 → 528.46 | 4.300 → 1.686 |
| Overlap | 188.82 → 225.39 | 4.847 → 2.903 | 199.76 → 284.48 | 4.988 → 3.347 |

The repeat produced the same Vulkan PNGs. With the same streamed binary, the near and overlap DX12 images changed at 1,765 and 573 pixels respectively, all by at most 2/255 per channel. The indexed overlap image changed at 80 pixels by 1/255. Use the first series for the visual comparison. These measurements cover a single GPU, a single rigid mesh asset and two instance counts.

## Reusing DX12 resources and combining visibility with camera rendering

The GPU work in the far view became shorter while DX12 wall time grew. A separate visibility submission had left several draw-only command lists between compute batches. An empty descriptor plan consumed an idle compute table and dropped its heaps. Each timed submission also allocated its own query heap and 16-byte committed readback. The following changes keep profiling and live feedback enabled.

1. Empty descriptor layouts leave idle compute pages untouched. Heaps return only after confirmed completion.
2. A DX12 context retains up to 64 idle timestamp pairs. The last owner releases a pair after both the queue frame and the profiling reader are done. This covers receipts consumed after retirement as well as readers abandoned before execution finishes. Ordinary buffer and texture readbacks share a separate best-fit pool of up to 64 resources and 32 MiB of buffer capacity. The current request determines the readable length and row layout.
3. Fully uploaded transient textures reuse the same device allocation and upload footprints for an exact format, extent and layer count. These are one-mip, single-sample UAV textures. Recording returns them to `COPY_DEST` after their last use, including any readback. Idle storage has a 128-image and 64 MiB device-allocation cap. Persistent resources, imported images and incomplete submissions never enter this free list.
4. On both backends the camera visibility dispatches and first camera pass use one command list and one timestamp interval. The cliff replay now submits five lists per frame instead of six. The profiler labels the combined interval `Visibility + …`. Shadows and reflections still use their own projections. Streaming and indexed page requests on one list retain separate output indices.

Each instance computes its own geometry cut. Atomic OR collects their requests in a shared bitset for each mesh. The cliff has 611 nodes, so the payload falls from 2,444 bytes for one instance or 4,888 for two to 80 bytes in both cases. When only pinned pages fit or every page is resident, that mesh cannot change residency and sends no readback. All other meshes continue to request pages every frame. No sampling cadence, LOD tolerance or page budget was changed.

### Controlled replay on the RTX 4090

Each DX12 binary replayed all four camera tracks twice, once in forward build order and once in reverse. Vulkan repeated that cycle for a total of four rounds after a slow overlap run. All rounds are included. Each track warmed up for 48 frames and timed 144. The resolution was 1920 × 1080 with native TAA and a 1 px threshold. The offscreen Studio workload excludes presentation, water, shadows and ray effects. Each cell shows total frames divided by total wall time in **FPS** followed by the **GPU milliseconds** averaged across the run medians. GPU figures sum pass timestamps per frame and omit gaps between submissions. Only the fourth change affects Vulkan.

| View | Baseline | 1. Heaps | 2. Timing and readback | 3. Textures | 4. Combined list | Vulkan before | Vulkan after |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Near | 246.4 / 2.435 | 303.7 / 2.454 | 383.1 / 2.445 | 410.0 / 2.312 | 411.8 / 2.312 | 337.9 / 2.875 | 332.9 / 2.876 |
| Far | 275.5 / 0.691 | 342.0 / 0.686 | 717.6 / 0.707 | 1326.3 / 0.646 | 1367.9 / 0.640 | 737.9 / 0.763 | 777.5 / 0.759 |
| Fast orbit | 239.7 / 1.468 | 300.7 / 1.478 | 559.6 / 1.504 | 666.5 / 1.413 | 675.2 / 1.401 | 539.6 / 1.649 | 559.3 / 1.649 |
| Overlap | 236.6 / 2.860 | 295.3 / 2.876 | 327.3 / 2.827 | 349.0 / 2.755 | 348.6 / 2.764 | 297.3 / 3.289 | 292.6 / 3.292 |

Each image cell below shows the worst mean absolute RGB difference and largest channel difference on the 0–255 scale, comparing the final frames of adjacent builds in each round. The last column is the largest number of pixels in any one capture with a channel difference of at least three.

| Change | Near | Far | Fast orbit | Overlap | Pixels ≥ 3 |
| --- | ---: | ---: | ---: | ---: | ---: |
| DX12 heaps | 0.000023 / 1 | 0.000003 / 5 | 0.000098 / 5 | 0.000224 / 2 | 3 |
| DX12 timing and readbacks | 0.000668 / 2 | 0.000000 / 0 | 0.000063 / 5 | 0.002226 / 68 | 387 |
| DX12 temporary textures | 0.000062 / 2 | 0.000000 / 0 | 0.000299 / 13 | 0.000000 / 0 | 57 |
| DX12 combined list and feedback | 0.000065 / 2 | 0.000000 / 0 | 0.000000 / 0 | 0.000000 / 0 | 0 |
| Vulkan combined list and feedback | 0.000001 / 1 | 0.000000 / 0 | 0.000203 / 13 | 0.000004 / 1 | 38 |

The main DX12 gain comes from eliminating repeated resource creation. For example, the texture step reduced far wall time from 1.394 to 0.754 ms, with only a 0.061 ms change to summed GPU intervals. The last step is close to flat on overlapping geometry (349.0 to 348.6 FPS). With an equal number of frames for each view, total DX12 throughput across the four tracks rose from 248.7 to 532.7 FPS. Vulkan moved from 419.7 to 421.2 FPS. The Vulkan far and orbit rates improved, while near and overlap lost about 1.5% by total wall time. The four near-view Vulkan runs after the change measured 338.6, 339.5, 315.1 and 339.5 FPS. For overlap they were 298.4, 278.4, 297.0 and 297.7. Their average GPU intervals stayed within 0.003 ms of the corresponding baseline averages. Retain these slower runs when interpreting the result. This sample does not establish a repeatable near or overlap gain.

In the host, completed receipts are polled with up to three frames pending. Different completion times can change which requests have arrived before the next draw. For example, the measured orbit uploaded zero page bytes with the original DX12 binary and 31,784,960 bytes with the final binary. No TAA or material settings changed. The largest adjacent-build pixel delta occurred at the timing/readback change. Compared with the earlier exact mesh reference, the forward overlap frame's RGB MAE moved from 0.6646 to 0.6628. This comparison does not prove temporal equivalence. The largest final cross-backend channel difference was 132/255.

### Vulkan resource reuse and synchronization

The Vulkan baseline above already recycled command buffers, compute descriptor pools, staging memory, storage arenas and samplers. It still created resources in the following hot paths. The new caches are internal to Vulkan. They require no scene changes or quality settings.

1. Reuse a transient image, memory allocation and view only for an exact match in format, extent, layer count and view kind. The next upload discards all old contents and replaces every layer. Only confirmed submissions return these resources. Imported and persistent images keep their original ownership and layout rules. Idle allocations are capped at 128 images and 64 MiB per device.
2. Best-fit, persistently mapped coherent buffers serve readbacks. The CPU copies only the requested ranges after the fence signals. Idle capacity is limited to 64 buffers and 32 MiB. Each timestamp page holds 64 independent pairs. The queue frame and the profiling reader must both release a pair before a new command resets it. An unconfirmed submission quarantines the pages with the device.
3. Each graphics surface retains descriptor pools and their allocated sets for its fixed layout. Draws rewrite every used binding. A completed page can serve fewer texture runs, and a clear-only pass takes no page. The idle limit is eight pages and 1,024 total sets per surface.
4. The batch dependency covers unchanged `GENERAL` images for compute and transfer. One graphics dependency covers shader inputs, instance data and indirect commands. Compute-to-compute barriers precede subsequent dispatches, including across intervening texture copies. Layout changes, external ownership transfers, reconstruction and host readbacks keep their own dependencies.

A separate diagnostic run after step 3 sampled 500 consecutive GPU intervals per view. Median gaps between adjacent intervals were 8.96–9.09 µs. These intervals exclude work outside the timestamp pairs and do not prove the GPU was idle. Five submissions per frame cost about 56–65 µs of CPU submission time. Near-view opaque HDR shading alone took a median 2.04 ms. The renderer retains all five profiling intervals, per-submission error handling and asynchronous feedback. The diagnostic instrumentation was removed before the final build.

#### Matched replay on the RTX 4090

The same 1,537,926-triangle cliff ran at native 1920 × 1080 with TAA, 1 px LOD, streaming, GPU queries and feedback enabled. Water, shadows and ray effects were disabled. Launch each version in its own process, warm up 48 frames per view and time 144 frames including queue drain. Run the Vulkan steps in forward order, run the DX12 reference twice, then reverse the Vulkan order. Cells show combined FPS across both runs and the mean of the two median per-frame GPU interval sums in ms. The reported rates are for an offscreen scene replay. They exclude window presentation and editor UI.

| View | Vulkan before | + Images | + Readback and timing | + Graphics sets | + Synchronization | DX12 reference |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Near | 316.8 / 2.886 | 331.3 / 2.822 | 348.5 / 2.746 | 343.4 / 2.750 | 352.6 / 2.720 | 399.8 / 2.334 |
| Far | 726.2 / 0.758 | 1197.9 / 0.750 | 1303.6 / 0.702 | 1284.0 / 0.704 | 1370.0 / 0.666 | 1325.9 / 0.649 |
| Fast orbit | 534.0 / 1.678 | 589.5 / 1.650 | 606.2 / 1.602 | 598.2 / 1.622 | 626.6 / 1.544 | 649.7 / 1.453 |
| Overlap | 279.0 / 3.331 | 294.5 / 3.243 | 302.1 / 3.186 | 303.5 / 3.186 | 306.5 / 3.155 | 343.9 / 2.753 |

Across equal frame counts for all four tracks, Vulkan throughput increased from 400.4 to 474.8 FPS. DX12 measured 519.3 FPS in the same series. Far-view Vulkan wall time dropped from 1.377 to 0.730 ms. Most of this gain appeared with transient image reuse. Near-view GPU intervals remained longer on Vulkan (2.720 vs 2.334 ms). The data does not isolate a compiler or driver cause. These results describe the tested hardware and views only.

Worst per-view RGB mean absolute error and largest channel difference across the two rounds, on the 0–255 scale. The last column counts the most pixels with at least one RGB channel differing by three or more in any single image.

| Comparison | Near | Far | Fast orbit | Overlap | Pixels ≥ 3 |
| --- | ---: | ---: | ---: | ---: | ---: |
| Transient images | 0.000012 / 1 | 0.000000 / 0 | 0.000257 / 13 | 0.000000 / 0 | 41 |
| Readback and timing | 0.000012 / 1 | 0.000000 / 0 | 0.000000 / 0 | 0.000000 / 0 | 0 |
| Graphics descriptors | 0.000000 / 0 | 0.000000 / 0 | 0.000000 / 0 | 0.000000 / 0 | 0 |
| Synchronization | 0.000000 / 0 | 0.000000 / 0 | 0.000000 / 0 | 0.000000 / 0 | 0 |
| Vulkan total | 0.000000 / 0 | 0.000000 / 0 | 0.000257 / 13 | 0.000000 / 0 | 41 |
| DX12 vs Vulkan | 0.007715 / 120 | 0.006516 / 47 | 0.008409 / 132 | 0.005541 / 89 | 1779 |
| Vulkan repeat | 0.000000 / 0 | 0.000000 / 0 | 0.000000 / 0 | 0.000000 / 0 | 0 |

The two final Vulkan runs produced identical last frames. The only end-to-end change within Vulkan was in the orbit. Feedback is asynchronous. Baseline uploads in the measured orbit were 30,867,456 and 30,703,616 bytes, compared with 31,784,960 bytes in both final runs. Endpoint comparisons do not measure full-sequence flicker.

The graphics descriptor step alone lost about 1–1.5% on the first three tracks before the synchronization change. To check the shipping combination, the final build was compared with a build discarding each completed graphics descriptor page. Run order was discard, reuse, reuse, discard with the same replay settings. Every final frame matched. The combined rate moved from 468.9 to 473.5 FPS. Near and far were effectively unchanged. Keep the cache for allocation reuse without assuming a uniform speedup.

| Final Vulkan build | Near | Far | Fast orbit | Overlap |
| --- | ---: | ---: | ---: | ---: |
| Discard descriptor pages, FPS | 348.5 | 1377.0 | 614.4 | 302.4 |
| Reuse descriptor pages, FPS | 348.2 | 1378.5 | 628.5 | 306.9 |

With external SVG resources in place, 1,708 of 1,712 Vulkan SVG captures matched the DX12 controls byte-for-byte. One hue rotation and three convolution cases differed by at most 2/255. The mesh gradient example had 14 pixels differing by 1/255. These are cross-backend comparisons. The DX12 captures reproduced all 1,712 local controls.

## Streamed material specialization and shared page budgets

The December 14 replay uses the same RTX 4090, cliff asset, camera tracks, frame counts and 1080p TAA settings as the matched replay above. The [lifetime review](audits/renderer-residency.md) preceded these measurements. For each backend the isolated run order was review, specialization, budget, budget, specialization, review. Each cell shows combined wall FPS and the average of the two median per-frame GPU interval sums in milliseconds.

| Backend and view | After review | Fixed-material resolve | Shared budget |
| --- | ---: | ---: | ---: |
| DX12 near | 390.2 / 2.342 | 399.2 / 2.297 | 409.8 / 2.303 |
| DX12 far | 1324.6 / 0.648 | 1311.9 / 0.643 | 1345.4 / 0.645 |
| DX12 orbit | 653.5 / 1.442 | 661.8 / 1.426 | 666.5 / 1.434 |
| DX12 overlap | 342.8 / 2.746 | 343.8 / 2.748 | 346.0 / 2.735 |
| Vulkan near | 352.4 / 2.704 | 372.3 / 2.559 | 370.2 / 2.567 |
| Vulkan far | 1378.7 / 0.665 | 1366.6 / 0.660 | 1374.4 / 0.662 |
| Vulkan orbit | 615.9 / 1.589 | 648.2 / 1.497 | 640.0 / 1.507 |
| Vulkan overlap | 305.6 / 3.151 | 317.1 / 2.997 | 316.9 / 3.004 |

A streamed draw used to force the entire table through the graph interpreter. Fixed tables now use specialized kernels, including block-compressed textures and reconstruction guides. Adding even one graph selects the interpreter for the table. Pipeline warmup uses the same key. In the uncompressed Vulkan resolve, specialization removes the single function-local array from the SPIR-V. The instruction count changes from 55,409 to 55,067 and static image fetch instructions from 804 to 801. These counts describe compiled code. Hardware register occupancy and memory traffic were not measured.

All 16 paired endpoint images for specialization matched exactly. After the budget change the only difference was in one DX12 near view, where 380 pixels changed by at most 2/255. A preliminary run overlapping other workloads had a different feedback schedule on the second cliff. Comparisons use the isolated trials above. Small far-view differences reversed with run order. The budget change is for bounded residency and has no consistent speed advantage in this single-asset test.

### Memory contract

`NativeContext::set_geometry_page_budget(bytes)` sets a shared child-page payload limit for streamed meshes. The default follows the remaining geometry pool (initially 2048 MiB). A lower explicit page limit and each mesh's construction limit still apply. On first use, a camera shares a single allocation across instances and apportions bytes by active mesh, satisfying small meshes first. A new physical size invalidates the old addresses. The virtual address range stays fixed. A weak least-recently-used queue evicts invisible allocations under pressure. Queue receipts protect resources already in use. Page selection partitions positive GPU requests by recency before sorting only missing uploads. The CPU continues to decode selected blocks and submit transfers.

A zero budget retains the coarsest renderable cut. Root slots, driver allocation padding, outstanding queue leases, traversal metadata and exact geometry for separate passes are outside this limit. The limit applies at the next streamed camera recording. Rapid changes to the active set can incur re-uploads. The two-asset pressure test covers starvation, sharing across cloned contexts and readmission after eviction.

## Sparse shadows and scene visibility

`ShadowSettings::virtual_pages` enables two-level directional shadows. The atlas reserves whole parent projections and local cube faces first. The renderer ranks cells in each split's 4 × 4 grid using the camera receiver frustum and snaps projections to stable texel positions. Local faces and missing children remain usable when space is tight. Child pages preserve the caster depth range and include filter borders. A matching set of immutable casters and projections reuses the whole submitted atlas. A changed transform, mask, light projection or tile layout invalidates the atlas. Deformation and GPU-selected model LOD force a redraw. Allocation is CPU-driven and this version redraws all selected tiles together. The feature defaults off.

At 1080p with the Sunlit and Stern study presets, the following numbers are GPU medians in milliseconds over the last 16 of 24 static frames. These runs include shader compilation in other processes. The important comparison is the disappearance of the shadow pass on identical frames. Every cached image matched its redrawn counterpart. The fine-page and conventional images differ by an average of 0.312 and 0.443 levels on an 8-bit channel for Sunlit and Stern respectively. Moving lights and moving casters still pay the redraw cost.

| Backend and pose | Conventional redraw | Fine-page redraw | Fine pages reused |
| --- | ---: | ---: | ---: |
| DX12 Sunlit | 23.96 | 33.75 | 21.65 |
| DX12 Stern | 28.51 | 28.84 | 21.01 |
| Vulkan Sunlit | 22.64 | 34.92 | 22.62 |
| Vulkan Stern | 24.30 | 32.09 | 17.23 |

The ordinary PBR path now dispatches independent instance windows for each light projection. Reflection, refraction, motion, deformation and transparent layers retain the matching pass filters and transform tables. The GPU tests rigid bounds, treats posed bounds conservatively and selects model LOD. Binding order and command encoding stay on the host. The default threshold is 1,024 instances. Use `Renderer3D::set_gpu_visibility_threshold(1)` to request this path for small scenes, or `usize::MAX` to obtain a host reference. Buffer limits and the dedicated virtual-geometry path take precedence.

## Rigid ray updates and reconstruction

DX12 and Vulkan retain immutable bottom levels and the material face table across rigid moves when the ordered set of mesh identities matches. Equal instance counts use an out-of-place update of the top level. A changed instance count rebuilds only the top level. A changed mesh set, rejected upload or unsubmitted source requires a full build. The previous allocation stays live for an update without retaining an entire chain of previous frames. Metal keeps its full build path pending hardware verification.

`Renderer3D::set_ray_budget` controls secondary travel distance in world units, maximum reflection roughness and whether a bounce evaluates direct sunlight. The default preserves unrestricted range, every roughness and direct sunlight. The primary shadow range and offline path integrator are independent. A single signal goes straight from reconstruction to shading. Two signals use two packed rows, three use three, in diffuse, specular, shadow order. A single effect saves a 24-byte-per-pixel intermediate and one full-resolution copy, about 47.5 MiB at 1080p. NRD and DLSS RR remain separate reconstruction options.

The following focused end-to-end measurements render 1920 × 1080 and wait for each submitted frame. They use 12 warmup and 48 measured frames. The first scene has 16,384 instances with one moving caster and four shadow projections. The second has two instances of a 73,728-triangle grid with hardware ray shadows. Its reference alternates identical mesh data with distinct identities to force rebuilding while retaining the same rendering targets. All four before/after pairs were pixel-identical.

| Backend | Host visibility FPS | GPU visibility FPS | Full rebuild FPS | Rigid update FPS | Median CPU scene setup, rebuild → update |
| --- | ---: | ---: | ---: | ---: | ---: |
| DX12 | 231.4 | 376.8 | 162.1 | 608.0 | 4.44 → 0.88 ms |
| Vulkan | 235.1 | 408.2 | 171.2 | 580.0 | 4.06 → 0.86 ms |

TAA now accepts uncovered history only when the current footprint contains sky. It clips history along a color vector and reduces trust as depth and object tests reject taps. Thin foreground detection uses object coverage even over another opaque object. The interior regression previously returned 180 for a current sample of 16 after the previous sky disappeared. The new output is 16. The moving Tidewatch camera advances by 0.004 radians per frame. After 24 frames, mean absolute change was 0.162/255 with a peak of 122/255. A last-frame comparison cannot establish temporal stability. Features smaller than a pixel can still disappear when no sample covers them.

## Instance scaling and diagnostic views

The stress scene uses a single 1,537,926-triangle Coastal Cliff 04 mesh in Studio's runtime. Seven instances represent 10,765,482 input triangles and 66 represent 101,503,116. All instances reuse the same geometry and material. This tests repeated detailed objects, visibility, and dispatch overhead. It does not measure memory demand for 100 million unique triangles. For zero-based instance `i`, translation is `((i % 3 - 1) * 82, (floor(i / 3) % 4 - 1) * 9, -floor(i / 12) * 23)`.

Use native 1920 × 1080 TAA, sky, 1 px LOD error, no shadows or ray tracing, pitch 0.14 radians and yaw `(frame - 72) * speed`. Near, far and orbit distances are 0.56, 3.0 and 1.2 times the scene radius. The respective speeds are 0.001, 0.001 and 0.047 radians per frame. Reset history for each track, warm up frames −48 through −1 and measure 0 through 143 with a final queue drain.

Previously each visible instance issued its own sequence of traversal and raster dispatches. Now instances of the same mesh share a dispatch sequence. Each Z slice evaluates its own LOD and transform, with an independent cut and a shared page request bitmap. Ties still use the original instance order. Groups split at the device storage and dispatch limits. In the 66-instance orbit, the number of traversal batches fell from 66 to one. In the last near frame, frustum culling removed eight instances before the remaining 58 entered the batch.

| Backend | Instances | View | FPS before → after | GPU median ms before → after | GPU p95 ms before → after |
| --- | ---: | --- | ---: | ---: | ---: |
| DX12 | 7 | near | 277.53 → 298.69 | 3.41 → 3.08 | 4.04 → 3.75 |
| DX12 | 7 | far | 604.31 → 689.65 | 1.52 → 1.30 | 1.89 → 1.69 |
| DX12 | 7 | orbit | 366.59 → 412.62 | 2.66 → 2.30 | 3.29 → 2.94 |
| DX12 | 66 | near | 2.74 → 120.10 | 23.60 → 8.27 | 55.11 → 8.90 |
| DX12 | 66 | far | 2.56 → 160.98 | 18.67 → 6.17 | 42.34 → 6.45 |
| DX12 | 66 | orbit | 3.49 → 93.35 | 47.60 → 10.33 | 69.51 → 13.31 |
| Vulkan | 7 | near | 279.48 → 300.97 | 3.40 → 3.15 | 3.93 → 3.64 |
| Vulkan | 7 | far | 639.40 → 710.54 | 1.48 → 1.32 | 1.76 → 1.67 |
| Vulkan | 7 | orbit | 370.60 → 407.53 | 2.63 → 2.37 | 3.61 → 3.10 |
| Vulkan | 66 | near | 81.98 → 107.77 | 12.12 → 9.23 | 13.09 → 9.80 |
| Vulkan | 66 | far | 112.71 → 140.26 | 8.85 → 7.13 | 9.05 → 7.51 |
| Vulkan | 66 | orbit | 74.41 → 87.59 | 13.21 → 11.32 | 16.10 → 13.84 |

The first DX12 66-instance baseline overlapped other jobs. A second replay ran the 66-instance track alone in each executable, before then after. The old build again stalled. Its wall time far exceeded the measured GPU intervals. The experiment demonstrates that batching removed the collapse on this workload. It cannot partition that gap between CPU submission, driver work and stalls, or predict a general speedup factor. Both builds used the same camera poses. The three batched endpoints matched the reviewed images pixel for pixel. Repeating the old build changed only 45 near pixels by at most 2/255.

| DX12 repeat | FPS before → after | GPU median ms before → after | GPU p95 ms before → after |
| --- | ---: | ---: | ---: |
| Near | 4.31 → 121.35 | 55.13 → 8.21 | 61.35 → 8.72 |
| Far | 3.49 → 164.35 | 36.96 → 5.91 | 48.38 → 6.26 |
| Orbit | 3.77 → 94.48 | 52.61 → 10.34 | 74.56 → 13.26 |

At both scales, the end-of-orbit counters show 169,594,264 bytes of resident geometry (161.7 MiB) and 163,885,056 bytes of surfaces (156.3 MiB). These counters exclude other allocations such as transient scratch, driver overhead and the compressed source. They are not a peak VRAM measurement. The 66-instance orbit uploaded 69,304,320 bytes of pages over 144 measured frames after batching on both backends.

Across the six stress endpoints, the largest DX12 change occurred during the 66-instance orbit. There were 263 pixels with at least one channel changing by 3/255 or more, with a peak of 48/255. The page upload schedule changed in this view. The near and far 66-instance endpoints differed by at most 2/255. Vulkan changed just 12 pixels by 1/255 in the near view and matched exactly in the other five. Comparing the two backends after batching, the largest peak was 138/255 in the 66-instance orbit, with mean absolute RGB error 0.049/255.

Studio's **Render → GPU diagnostics…** shows meshlet identity, LOD, pinned versus streamed pages, triangle coverage before depth testing and a material work estimate. Only Overdraw enables the extra coverage counter. The geometry views use single-sample streamed visibility. Gray surfaces fall outside that path. Material cost is based on shader inputs and graph operations. Use the Profiler to measure actual queue time. The smoke test cycles through the five views and back to Lit. Across DX12 and Vulkan, excluding the status bar, the Meshlets captures differed at 198 pixels, 69 of them by at least 3/255. A change of cluster ID can change the entire display color.
