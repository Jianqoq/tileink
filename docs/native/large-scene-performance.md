# Large scene measurements

> Historical results from before 3D lighting was removed. For the current rendering behavior and tests, see [surface materials](surface-materials.md).

Release builds on Windows with an NVIDIA GeForce RTX 4090 (24 GiB). Compare rows within a pair only.
FPS includes submission and completion at the application boundary. It is not
the reciprocal of a single GPU timestamp. Images are the last presented
1920 x 1080 frames. MAE uses all RGB channels in 8-bit code values. A peak
is the largest absolute channel delta, and D3 counts pixels with at least
one channel differing by three or more. A single run includes scheduling
noise. In particular small changes are not evidence of an improvement.

## 1. Rendering audit

| DX12 scene | Before FPS | After FPS | MAE / peak | D3 |
|---|---:|---:|---:|---:|
| 16,384 moving instances |354.8|383.1|0 / 0|0|
| Rigid ray scene with TAA |515.1|569.7|0.112 / 151|5,005|
| Tidewatch, fixed |9.24|9.82|0 / 0|0|
| Tidewatch, orbit |8.92|9.13|0 / 0|0|

Rigid motion keeps compatible TAA history. Denoiser history is invalidated
independently. A separate punctual shadow regression compared all atlas
pixels with and without indirect draws, reducing 10,000 mismatches to zero.
See [audit findings](audits/large-scene-rendering.md).

## 2. Independent geometry

100 adjacent, distinct 708 by 708 height grids, 100,252,800 input triangles,
1,596,182 meshlets. No shared instance shortcut. Native TAA, one pixel
error, 512 MiB child budget plus pinned roots and tables, no shadows or
ray effects. A small camera oscillation covers all 100 meshes in the wide
view and eight in the close-up. Use 40 warmup and 60 measured frames.
Construction and initial spill are excluded. The compressed geometry was
8,882,427,512 bytes. The test uses a generated terrain, not a single scanned
asset. It does not measure loading a prebuilt archive at startup.

| Stage | Wide FPS | Close FPS | Wide / close peak vs DX12 RAM |
|---|---:|---:|---|
| DX12 in memory |1.54|152.95|0 / 0|
| DX12 disk-backed refinement |1.72|280.98|2 / 1|
| Also restrict sparse raster dispatch to physical slots |1.86|256.05|2 / 1|
| Also match retired upload/storage sets by count |54.18|294.20|2 / 1|
| Vulkan final |67.19|299.13|17 / 1 vs final DX12|

The isolated sparse dispatch run was slower in close-up. The close-up
falls back to the dense kernel where appropriate. Timings fluctuate with
asynchronous refinement. Do not attribute all gains to disk streaming.
A 3.28M-triangle reduction with the same 100 independent draws still
took 422.28 ms on the CPU. Matching completed resource sets reduced that
to 5.14 ms. The regression test reuses 24 of 24 buffers, previously zero.
An attempted change to parent-first traversal regressed the repeated
rock far view from 162.16 to 157.77 FPS and was discarded.

## 3–4. Shadow paging and exact geometry

Tidewatch, DX12, TAA, 4096 shadow atlas with four parents, procedural
ocean, sunlit and orbit cameras. The first line was run again immediately
before the page implementation to limit load differences.

| Stage | Still FPS | Orbit FPS | Still MAE / peak | Orbit MAE / peak |
|---|---:|---:|---:|---:|
| Priorities from frustum |8.36|8.36|—|—|
| GPU receiver demand, per-page refresh |8.53|7.88|0.318 / 127|0.227 / 109|
| Direct region publication and exact geometry leases |86.11|59.72|0 / 0|0 / 0|

Step 3 reduced median orbit GPU duration from 34.13 to 28.90 ms but
regressed wall FPS. Step 4 removed a 64 MiB staging surface and its extra
submission. The main CPU saving is keeping frequently requested full
meshes alive across serial frame waits. This trades up to 256 MiB per
view for the avoided decoding and upload, outside the child page budget.
The GPU counts visible directional receivers. CPU code still assigns the
physical slots and decides which caster bounds have changed. Local lights
get per-face caching. They do not receive directional child projections.

## 5. Dynamic probes

Tidewatch, same fixed camera, dynamic GI and probe reflections. With the
default 3³ grid and three bounces, 77.72 → 77.71 FPS. Mean / peak were
0.251 / 126. A 4³ grid with four bounces and two iterations per submission
ran at 78.20 FPS and changed the mean / peak to 0.549 / 153 relative to
the original. These steady-state FPS exclude initial capture and cannot
estimate the cost of recomputing an animated field. The new method
interpolates distance moments and suppresses back-facing probes. It does
not guarantee visibility through arbitrary thin walls.

## 6. Deforming ray geometry

DX12, 72 by 72 grid, 10,368 triangles, 12 warmup and 48 measured frames,
median of three runs with TAA. The original static bind pose ran at
554.5 FPS but produced incorrect moving shadows. Rebuilding each pose
ran at 190.5 FPS. Refitting the existing BVH ran at 251.0 FPS, with
0.972 / 103 mean / peak differences from the bind pose. Compared with
rebuilding, the mean / peak were 0.130 / 151 with 5,097 D3 pixels.
The rebuilt scene reset temporal history on every pose. With TAA disabled
the two correct variants were pixel-identical at 196.8 and 255.7 FPS.

GPU deformation is read back once per changed pose for the CPU BVH refit
when needed. A changed hardware acceleration structure still has to be
built. This workload isolates the ray update cost and does not estimate
the whole cost of a complex character. Set `Material.ray_visible` or
`extras.tileinkRayVisible` on a glTF material to control ray participation.
This controls the whole surface in the ray scene, independently of raster
visibility. It is not a per-light or per-effect mask.

## 7. Sky, clouds and the day cycle

The camera gets a separate 640 × 360 cloud view at 1080p (3.52 MiB).
The previous spherical lighting texture had only 64 rows across 45
degrees. The new image follows the unjittered camera. Integration varies
from 24 to 128 steps to avoid banding on oblique rays. In a 301 × 97
area above a Breakwater roof the number of red-channel second differences
of at least 8 at three-pixel intervals fell from 3,467 with a fixed
24 steps to zero. This is a diagnostic for that view.

`Settings.weather` controls simulated hour, day duration in seconds, cloud
coverage, wind, fog and night lighting. A stationary camera with a fixed
weather clock can reuse its sky. With the clock running, sky and IBL work
can be queued alongside shadows using `Settings.async_sky` or
`Renderer3D::set_async_sky`. This is opt-in on DX12 and on renderer-owned
Vulkan devices with an extra compatible queue. Other devices run serially.

With moving sun and waves at the same harbor camera, 12 warmup frames
and 60 timed frames, median of three alternating trials, the second
queue was slower on this device. These measurements precede the last
water filtering change. All six comparisons were pixel-identical.

| Backend | Serial FPS | Async FPS |
|---|---:|---:|
| DX12 |196.74|184.57|
| Vulkan |205.25|191.61|

### Shadow and sky checks

Breakwater originally used raster shadows with TAA. The 4096 atlas
contained 1024-wide parent projections. Increasing atlas size to 8192
reduced steps in the test rock's shadow from about four to two pixels
but reduced DX12 throughput from 336.58 to 190.12 FPS. Adjusting split
placement for large depth ranges achieved about two pixels at the
original budget. Across the same harbor frame, that change and the
camera cloud view together measured 335.24 FPS, compared with the
original 336.58 FPS. The largest remaining steps depend on the receiver
angle and on the available shadow resolution.

The boat shadow revealed two further issues. The ocean sampled the parent
shadow tile with one depth comparison and changed cascades abruptly. It
now filters nine visibility values with quadratic B-spline weights,
clamps the footprint to that tile and uses the finest light projection
covering the complete footprint, regardless of the camera depth split.
Only its guard band blends toward the next coarser projection. Fog follows
the opaque camera overlap with a single comparison per step.
The water receiver uses raster shadow maps even if the solid objects have
ray-traced sun shadows.

In the first DX12 capture, the number of adjacent vertical drops greater
than 38 in green over x = 711–784 and y = 760–856 fell from 61 to 8
with filtering alone. The largest drop fell from 73 to 42. Turning off
screen-space reflections left 62 drops, disabling shadows left zero.
This diagnostic missed a discontinuity in sharpness between cascades.
An overhead, still-water regression now checks both intermediate
visibility with screen AA disabled and the effect of varying the overlap
on the silhouette while preserving lit and occluded interiors.

Blending only at the camera split still left an upper edge 17–20 pixels
wide and a lower edge 4–5 pixels wide in the test image. The overlap
hid the abrupt switch without recovering the missing spatial detail.
Moving an overhead test camera by 0.2 mm across its split with blending
disabled previously changed green by up to 37 codes. The new regression
limits that change to two when the fine tile still covers the receiver.
Map boundaries still exist. A zero transition explicitly requests a
hard switch there. With overlap enabled, the final three-texel-wide
diameter of a filter always stays within its tile. This change applies
to the spectral water receiver only. Opaque geometry has its own
receiver-plane bias, PCSS and virtual page lookups.

For the still-water capture, measure horizontally on rows 845, 875 and
888 over x = 560–779. The distance between 10% and 90% of each row's
green-channel contrast was 17, 20 and 19 pixels with camera-only blending
and 4, 4 and 4 pixels with light-space selection. Rows 955 and 970 were
4 and 5 pixels in both images. The selection preserves fine coverage
where available. It cannot create higher spatial resolution beyond the
actual boundary of a fine projection. A moving wave can still change the
shadow's silhouette.

### Residual shadow aliasing

On the same still water with the updated selector, the remaining
staircase comes from rasterizing the caster into a finite shadow map.
For y = 1005–1050 at x = 686–780, locate each row's interpolated
half-contrast crossing in green, fit x against y, then measure the RMS
horizontal residual in screen pixels. Only the atlas limit changes in
the first three rows. The camera, 1080p output, requested resolution of
2048, virtual pages and the shadow filter are fixed. FPS here is a
single DX12 run, excluding construction and warmup.

| Atlas | Parent tile | AA | RMS px | Logical attachments | FPS |
|---|---:|---|---:|---:|---:|
| 2048 | 512 | TAA |1.582|169 MiB|355.90|
| 4096 | 1024 | TAA |0.765|217 MiB|347.99|
| 8192 | 2048 | TAA |0.362|409 MiB|312.39|
| 4096 | 1024 | Off |0.797|177.4 MiB|360.18|

TAA accumulates different camera samples of the same shadow map.
It cannot recover the original light-space edge from those samples.
The larger atlas costs another 192 MiB for this view. The project still
uses 4096.

The half-contrast level uses the green values at the two ends of
each scanline. A second sweep varied the screen filter with the 4096
atlas. Each view rendered 72 frames, including 12 warmup frames. The
following statistics use the final still image. Both APIs returned
the same values at the precision shown.

| Screen AA | RMS px | Largest deviation, px |
|---|---:|---:|
| Off |0.797|1.300|
| SMAA 1x |0.797|1.300|
| MSAA 2x, 4x or 8x |0.797|1.300|
| FXAA |0.682|1.240|
| TAA |0.765|1.231|
| TAA + MSAA 4x |0.765|1.231|
| SSAA 2x2 |0.777|1.281|
| SSAA 4x4 |0.766|1.218|
| TAA + SSAA 2x2 |0.762|1.208|

This is the projected shadow inside a water surface. MSAA covers
geometry samples before the ocean pass. TAA receives the ocean's
shaded pixels, including their filtered shadows. With this camera
FXAA reduced the RMS by about 14% and TAA by about 4%. Even the
8192 atlas without screen AA reached 0.405 px, compared with 0.362
with TAA. This test measures a local static silhouette. It cannot
rank motion stability or overall image quality.

### Final comparisons

With a stationary Tidewatch camera and a fixed sun, the weather test
adds 63% cloud coverage and height fog to the physical sky. Values are
single runs with TAA. The sky can be cached after warmup. The higher FPS
in the cloudy view is within run-to-run variation. The large color
difference is expected when changing the weather.

| Backend | Sky FPS | Clouds and fog FPS | MAE / peak | Noon FPS | Midnight FPS |
|---|---:|---:|---:|---:|---:|
| DX12 |82.33|84.54|19.436 / 91|81.56|78.25|
| Vulkan |86.71|86.89|19.436 / 91|86.08|86.05|

A final moving-clock check of serial versus asynchronous sky computation
gave 190.26 → 186.63 FPS on DX12 and 201.28 → 195.75 on Vulkan.
The two queue configurations produced identical last frames on each API.

For the harbor camera the following rows compare the original single
water tap, nine filtered taps with a camera split, and the final filtered
light-space selection. Each entry is the median of five runs. GPU times
are the medians of the per-run GPU medians. These are quality fixes.
Wall times were noisy during builds, with the DX12 single-tap runs
ranging from 141.16 to 341.03 FPS.

| Backend | One tap FPS / GPU ms | Camera blend FPS / GPU ms | Final FPS / GPU ms |
|---|---:|---:|---:|
| DX12 |305.31 / 2.344|311.42 / 2.389|331.87 / 2.313|
| Vulkan |348.49 / 2.488|335.47 / 2.505|333.13 / 2.425|

Relative to the one-tap build after the cloud and rock fixes, the final
harbor image changed by 0.0202 / 73 on both backends. Relative to the
camera blend the difference was 0.0139 / 51. Across the entire series,
including changes to sky rendering and split placement, the original
harbor frame differed from the final image by 0.572 / 110 on each API.
On the fixed and orbiting Tidewatch cameras, the water and fog changes
measured 87.36 → 80.62 and 73.76 → 73.23 FPS on DX12 and 84.27 → 86.23
and 75.36 → 74.50 FPS on Vulkan. Both APIs measured 0.0136 / 144 and
0.0182 / 117 for the two views. These single-run timings include
variation in the much larger mesh workload.

## 8. Studio profiler

At the same Tidewatch physical-sky camera, adding resource capture
measured 85.27 → 83.68 FPS on DX12 (repeat 83.16). The final frames were
pixel-identical. This comparison isolated the profiler change before
subsequent shadow and cloud fixes. The extra CPU tracking runs when
timing is enabled. It does not read back the contents of the images.

Resources shows declared image and buffer sizes, transient allocation
requests, uploads and last-writer dependencies, including ordered writes.
Totals count logical bindings. They do not measure unique physical VRAM,
unreported driver allocations or a critical path. GPU max locates the
longest measured submission. Two submissions on different queues can
overlap. The timeline still displays their individual durations.

## 9. Breakwater

[Breakwater](https://github.com/Jianqoq/tileink/blob/0a055ce01454643c79a48ec3616212f798aa0d37/games/breakwater/README.md) is an original Studio
project. It reuses four village designs across 49 islands with dwellings,
trees, piers and lighthouses. Six ferries move alongside the pilot and
the launch. The game covers roughly 1.7 km per side. Its 244,638 reported
triangles are a different workload from the independent terrain above.

The table compares zero LOD error to one pixel with the same GLB and
lighting. The camera and weather are frozen, with a single 1080p game
view and 12 warmup frames before the timed 60. It measures rendering, not
the entire editor or a moving simulation. LOD is a control comparison
for a new scene with no earlier playable counterpart. The low-poly scene
does not demonstrate a large-mesh simplification gain.

| Backend and camera | 0 px FPS | 1 px FPS | 0 px / 1 px GPU ms | MAE / peak |
|---|---:|---:|---:|---:|
| DX12 harbor |317.46|331.87|2.390 / 2.313|0 / 0|
| DX12 aerial |495.68|514.75|1.291 / 1.335|0 / 0|
| Vulkan harbor |336.00|333.13|2.513 / 2.425|0 / 0|
| Vulkan aerial |559.44|578.26|1.334 / 1.336|0 / 0|

Values are medians of five alternating runs. Some wall FPS changed in
the opposite direction from GPU durations. With this asset both levels
reported 244,638 triangles in the harbor. Neither the small increases
nor the decreases establish a reliable LOD benefit here.

### Final backend comparison

The following rows compare identical fixed inputs on DX12 and Vulkan.
Playback screenshots have different simulation and status-bar timings
and are excluded from these pixel counts.

| View | MAE | Peak | D3 |
|---|---:|---:|---:|
| Breakwater harbor |0.0008|69|157|
| Breakwater still water |0.0007|69|144|
| Breakwater aerial |0.0001|19|6|
| Tidewatch clear sky |0.0045|87|897|
| Tidewatch clouds and fog |0.0034|71|605|
| Tidewatch noon |0.0025|41|399|
| Tidewatch midnight |0.0011|17|112|
| Tidewatch orbit |0.0045|60|560|

Both project editors ran the play test and captured the split and game
views. Both standalone executables presented eight smoke-test frames at
960 × 640. The Vulkan standalone smoke test requests the Khronos
validation layer. Set `VK_LAYER_PATH` to its manifest directory if it
is installed locally without system registration. Ordinary play does
not require that layer.

### Visual review and regression checks

The audit, terrain, shadow, probe, ray, profiler, weather and project
captures were reviewed and accepted on 2026-12-14. This includes the
water filter and split correction. The remaining shadow sampling error
is measured above. Increasing the atlas limit was a diagnostic only.

With external SVG resources available, each backend reproduced all
1,712 of its own reference outputs byte for byte. Across backends,
one hue rotation and three convolution cases still differ by at most
two channel codes. The six brush, blur and shader example outputs also
matched the prior run on their respective backends. Tracked PNGs were
left unchanged.
