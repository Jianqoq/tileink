# Hybrid secondary lighting and probe reconstruction

## Overlapping estimators

The [first hybrid sweep](hybrid-rebuild-v1.md#daylight-diagnosis) found steps on a curved terminator and separate bright ground patches. The visibility change in `38848e22` removed the steps in hybrid. The ground remained unstable, including in the low-sun case. This follow-up tests whether secondary lighting adds the same reflected energy twice. The permanent cases and comparison images are in [transport_quality](../../../tests/transport_quality). See [research credits H1, H9, H11, H13, H17, H22, H24, H25, D84 and D112](../research-credits.md).

### Setup and evidence

Baseline `24d57614` on `codex/hybrid-rebuild` uses the shader from `ce7078d8`. RTX 4090, driver 621.47, DX12 and Vulkan, release, one test thread. The image loop uses the unmodified case cameras and geometry, 1920 × 1080 raster primary, hardware queries, native DLAA, NRD where applicable, fixed 16 ms, up to six optical events, one probe direction per eligible diffuse pixel, four distance levels, 32 base direction bins and the shared R2 shift. The images use the same display transform and frame sequence through frame 30. References are the fixed denoised Cycles 8192 SPP PNGs. The earlier baseline used SDK 616, the new DX12 image run loaded 620 and focused transport checks loaded 616. These are correctness observations. No timing or throughput comparison.

* In the old Vulkan `atmosphere_horizon` PNG the pixel (954,761) was (251,250,247). Cycles was (170,176,179), DX12 was (170,176,180). In the rectangle [910,1040) × [746,781) there were 3819 pixels above 220 display luma, versus zero in Cycles, DX12 and both Vulkan path images. The particular location can move on a repeated capture.
* In an isolated instrumented replay based on `38848e22`, disabling the indirect levels reduced a Vulkan pre-AA ground peak at (809,866) from 3.8274 to 0.6741 linear luma. DX12 at (1017,961) went from 2.4308 to 0.6933. Direct lighting at those points was unchanged. An initial attempt to inspect disabled GI layers had no such resources, so the control uses the common outputs. The later spatial glass fallback change is inactive here.
* In another replay, tagging the actual light path in the probe buffer gave a Vulkan maximum at (756,866) with 66.3485 from explicit lighting at metal, 1.1193 from reflection escape and 0.2807 from other paths. DX12 at (917,862) had 24.8787, 0.4144 and 0.2825 respectively. The 97–98% fractions apply only to those lookups. Both estimators were nonzero for 4204 and 4220 rays respectively. This alone does not establish a bias.

### White furnace and decision

A normal-incidence camera-only mirror sees rough white metal (perceptual roughness 0.35) reflecting either a unit sky or a finite square. The focused 129 × 129 check integrates the GGX slope CDF in 1024 strata, including exit masking and the azimuth covered by the square. The sky covers a hemisphere. The square has half-width 4 at distance 2 and covers less. The first diagnostic printed the infinite-sky expectation for both sources. The final check accounts for the finite panel. Toggling the caster's exclusion flag did not remove the emitter from the sampling distribution. It is not a way to isolate an emitter.

| Linear mean, raw reflection | Independent integral | Baseline Vulkan SW / HW | Corrected Vulkan SW / HW |
| --- | ---: | ---: | ---: |
| Sky | 0.98191 | 2.00233 | 0.97846 |
| Panel | 0.96447 | 1.92486 | 0.96055 |

The old loop added full explicit glossy illumination and full reflected escape or mesh emission at the same secondary vertex. Both estimated the same integral. Following the sampling principles in H11 and H25, Tileink independently evaluates solid-angle densities for the two proposals and weights the overlapping terms with the power heuristic. The light density includes the discrete probability of the actual light in the sampled suffix. Reverse evaluation uses the same rotated sky distribution or emitter triangle, projected area and distance. The continuation density comes from the GGX visible normals. The branch test at glass excludes a transmission-only alternative. Primary, diffuse, analytic, terminal and delta contributions with no competing draw retain their weight. Existing Tileink light PDF helpers were factored out without changing the concatenated path shader. There are no extra complete paths, visibility queries, shadow rays or history buffers.

The focused furnace check failed before the change. With it, seven checks on each API passed, covering both intersection paths where available, sharp-to-glossy reflection, sky and delta connections, transmission, thin sheets and the white furnace. The 0.02 absolute tolerance is on linear energy. On the right plate in the two 1080p fixtures, display red went from 211.52 to 186.41 for the sky and 192.55 to 186.44 for the large mesh, against 187 in Cycles. The ideal left plate stayed about 187. The windows are defined in [the fixture notes](hybrid-rebuild-v1.md#grazing-and-white-furnace-snapshots).

| Display RGB MAE vs Cycles, 0–255 | DX12 before → MIS | Vulkan before → MIS |
| --- | ---: | ---: |
| furnace_sky | 7.2356 → 0.5412 | 7.2355 → 0.5413 |
| furnace_mesh | 1.8189 → 0.4190 | 1.8188 → 0.4190 |
| atmosphere_horizon | 1.4587 → 1.2278 | 1.5305 → 1.1759 |
| atmosphere_day | 1.7438 → 1.8483 | 1.7662 → 1.7722 |
| atmosphere_haze | 1.2115 → 1.1936 | 1.1887 → 1.1919 |
| hdr_spot | 1.8026 → 1.6560 | 1.9538 → 1.5707 |
| rough | 6.4330 → 6.4330 | 6.4192 → 6.4192 |
| mirror_shell | 4.0531 → 4.0508 | 4.0531 → 4.0509 |
| double_shell | 4.5711 → 4.5699 | 4.5711 → 4.5689 |
| vitrine_liquid_glass | 26.7546 → 26.7623 | 26.7937 → 26.7690 |

Retain the energy correction. Bright patches remain and some single-frame errors increase. In a separate MIS-only capture the maximum ground display luma for day / horizon was 245.86 / 195.28 on DX12 and 214.36 / 224.56 on Vulkan. A new thin horizontal feature in the Vulkan horizon snapshot runs from the right sphere toward x=1696 near y=755. The DX12 HDR image also has a bright patch near (671,818). The next check must inspect the probe signal over multiple frames and preserve the visible highlight on the conductor. Neither a single clean frame nor the furnace mean establishes convergence of indirect lighting.

## Bounded probe storage

### Evidence and correction

With MIS fixed at `a8f89807`, the low-sun image still produced a one-row bright feature, and an HDR test produced a different bright patch under the metal sphere. In an instrumented Vulkan horizon frame 34, direct light across the feature and its two adjacent strips was 6.24 / 6.11 / 6.36 before material weighting. The corresponding diffuse probe signal was 0.402 / 2.856 / 0.350. In another large horizon feature, the top level was missing and the center's effective sample support was 0.448, versus 5.846 and 4.090 on either side. On DX12 the HDR patch at (664,801) in frame 59 had 0.5008 indirect light versus the local median 0.0541. Its direct component was 0.2215 versus 0.2185. These are linear readbacks at particular frames, with separate units for each view.

The sparse intervals in H1 and Chandra assume a valid parent represents the untraced far portion of a clear interval. Once Tileink filled a layer's fixed storage, a child could still write clear transmittance for an interval with no parent. Integration then discarded its far hit or miss, including the sample's weight. Local probes with different support reconstructed different radiance. The fix writes the resolved parent index into a descriptor word whose count is dead, and deposits the complete ray at the last live node. Misses retain their zero-radiance sample weight. No ray is retraced.

This change alone left the finest pool vulnerable to many cells created by foreshortened views. In the new `indirect_far_field` regression, with a 64-probe base budget and 4 levels, 5,544 software-rendered Vulkan pixels could not allocate their own finest probe. Of these, 879 had zero reconstructed support. The screen-space projection onto a plane yields an area proportional to depth cubed divided by the absolute dot product of the view-to-point vector and the geometric normal [H26]. The square root gives a length for the existing spatial level selector. For orthographic projection the area scales inversely with the absolute incidence cosine. Allocation, deposit and lookup use the same projected footprint and overlap. With both changes the diagnostic counted zero unsupported pixels, using the original pool size.

### Validation

RTX 4090, driver 621.47. 1080p fixed poses, the default hybrid reconstruction with NRD and DLAA, six events, except the focused raw linear checks. PNGs use DX12 Agility 620 and Vulkan. Instrumented DX12 reads used runtime 616. The Cycles images use 8192 SPP with OIDN. No throughput comparison.

| Test | Before | Both changes |
| --- | --- | --- |
| Linear row error, 160 × 90 far field, expected green 0.5 | Vulkan software 0.5. Parent linking alone left Vulkan error 0.334 and DX12 error 0.5 | DX12 SW / HW 0.00879 / 0.00822. Vulkan SW / HW 0.00854 / 0.00857 |
| Rows with mean display green below 90, 1080p far field | Vulkan 681 of 1080 | Zero on both APIs. Cycles zero |
| Horizon excess over adjacent rows, P95 over 96 frames | DX12 0.1474. Vulkan 0.1621 | DX12 0.0193. Vulkan 0.0043 |

The horizontal metric uses the largest positive excess above both neighboring rows, averaged over a span of 104 pixels. It is a diagnostic, not a rule that horizontal highlights are wrong. The low-level far-field assertion compares to a known diffuse solution. It exercises hardware and software queries, deliberately fills the coarsest level, and retains all existing limits. Four other focused checks for occlusion, split continuity, changing surfaces and parallel planes pass on both APIs. A diagnostic typo was corrected before sampling. Two older one-level mirror lighting checks have failures predating this change. They remain visible with their original limits.

The isolated views and 11 affected production scenes were reviewed across both APIs. Single-frame RGB MAE moved from 1.228 to 1.221 on DX12 and 1.176 to 1.226 on Vulkan for the horizon. For `glass_caustic` it rose from 0.680 to 0.816 and 0.663 to 0.837 respectively. The ground caustic in that test remains visible. Continue evaluating the estimator separately from allocation. With the allocation correction alone the horizon still occasionally reached 37.38 DX12 and 16.94 Vulkan in ground linear luma, so those white patches cannot be considered resolved at this stage.
