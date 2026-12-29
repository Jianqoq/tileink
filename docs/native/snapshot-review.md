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

## Thin diffuse transmission

The Cycles leaf mixes two lobes with the same RGB. The visual test also set a relative native tint to that RGB, squaring it on backlighting in the path BSDF. The hybrid surface decoder discarded the tint, concealing the error in this case and producing untinted transmission in other materials. Keep the native relative-color convention and use the default white filter for two lobes of the same color. Carry the evaluated RGB filter in the existing tagged and full G-buffer records. Compare front and back illumination with a nonwhite filter including exact zero on both hardware and software traversal ([D80](research-credits.md)).

Before the fix the DX12 software query returned [0.3, 0.2, 0.4] for both sides. The new unfiltered test requires [0, 0.2, 0.1] on the back and retains the original front value. Both APIs now pass both layouts and traversal modes. In five scenes on each API the 1 and 4 SPP back-light errors went from 6.01 and 5.95 to 0.25 and 0.15. Front-light errors went from 0.29 and 0.30 to 0.21 and 0.17. The two hybrid leaf images stayed byte-identical. The OMM control still showed overly diffuse shadows independent of tint, with mean changes below 0.001.

## Reflected receiver motion and lighting

On a static mirror the horizontal center of the orange sphere was 738, 959 and 1181 pixels in Cycles and the full path tracer. In the hybrid renderer it stayed close to 738 for all three images, even after removing the unrelated light glint. Measure pixels with red above blue by 40 and above green by 25 in the comparison only. Neither the colors nor the coordinates appear in the renderer.

Review the off-screen hit in world space, its virtual position and the pose history required by reconstruction separately. [M1, D1, D78 and D81](research-credits.md) describe primary surface replacement and the guidance assumptions. In particular, the motion of the mirror surface does not describe a moving reflected receiver.

The unfiltered moving-target regression failed even before reconstruction. Behind a mirror, the hybrid path wrote primary mirror guides and could shade later hits from a shared irradiance lookup. The fix extends the hidden-receiver probe to a smooth opaque mirror followed by a diffuse surface. It shades the hit in world space and reconstructs the virtual surface in mirror space. Compute previous positions from the receiver's previous geometry and the previous reflecting triangle, with a geometric plane for a rigid mirror. Use the receiver depth, normal and motion for the diffuse and specular filters and final antialiasing. Reuse the existing optical sample and guide buffers. This is a single mirror replacement. Recursive curved mirror paths remain outside its scope.

On the first attempt the diffuse continuation sampled emission directly. Small emitters were missed. In mirror_shell, mean error worsened from 4.45 to 11.85 on both APIs. Instead make explicit light connections at the virtual receiver and omit the corresponding directly visible emission on the diffuse extension ([D27](research-credits.md), PBRT §13.4). The straight transparent sheet continues to use its own estimator.

In 14 scene poses per API, both backends now place the centers at 738.0, 959.4 and 1180.9 versus Cycles at 738.0, 959.3 and 1180.8. The middle frame has 173 pixels with a channel discrepancy over 64 instead of over 37,600. The mirror_shell mean dropped to 2.63 and the reflected alpha cards from 5.12 to 3.06. The last pose has a sharper local failure (40 → 49 worst tile) where a previous occluder shadow persists on the stationary reflected wall. The animated skin still has probe blotches. Keep these distinct from pose reprojection. Eleven raw and filtered regression tests per API passed, as did the layout compiler check for both shader formats.

## Light inside homogeneous media

The hybrid optical walker applied extinction on each segment and omitted in-scattering. A collinear light and camera on opposite sides of an index-matched slab give a simple check. With unit optical thickness, an isotropic phase and incident irradiance π, the expected value is the scattering albedo times exp(−1)/4. The old unfiltered red value was zero instead of 0.07358. A blocker and zero albedo must still give zero.

Accumulate the radiance source before reducing camera throughput. Trace light transmittance from the scatter point using a copy of its actual medium stack. Check interfaces, extinction, an intervening opaque surface and endpoint visibility separately. Stratify 16 distances and mix truncated optical depth with equiangular distance around finite lights using the combined PDF. Use uniform distance for short segments. References and limitations are in [D82](research-credits.md). There is no claim to simulate multiple scattering or curved light connections at dielectric boundaries.

The analytical slab, visibility and glass tests passed on both APIs, with hardware and software traversal. Both the global and pooled variants compiled to DXIL and SPIR-V. Seven scene controls per backend include a clear volume, absorption, glass, water and two fog scenes. At 1080p the beam mean fell from 21.97 to 12.14 and worst region from 83 to 27. The area shadow went from 34.45 to 16.75 and 119 to 28. The clear mean stayed at 0.17. Direct beams and occlusion returned. There is still visible noise and a darker room than Cycles, which includes up to six volume bounces.

## Match coefficients for the neutral volume snapshots

Cycles uses the same density times color for extinction and scattering in a standalone Volume Scatter closure ([D83](research-credits.md)). Tileink specifies a mean collision distance and the fraction scattered at a collision. The previous test material scattered 0.92/5.5 per metre but extinguished 1/5.5, adding absorption absent from the reference. Use unit albedo and 5.5/0.92 metres. This is an exact conversion for a neutral coefficient. An arbitrary chromatic extinction cannot be represented this way. The Cycles references and exposure remain fixed.

Repeat all three volume cases in all three modes on both APIs. Means for beams at 1/4 SPP fell from 3.21/3.00 to 1.45/1.21 and the soft shadow from 3.26/2.99 to 0.81/0.56 (rounded DX12, within 0.01 on Vulkan). Hybrid fell to 11.16 and 15.25. The clear control stayed at 0.17 hybrid. The corrected coefficients do not supply the missing indirect energy in hybrid.

## Analytic shadow visibility

The mirror's wall has its own correct static motion vector. A shadow cast onto it can move independently. The old diffuse signal still required one reservoir to choose among analytic, area and sky samples before tracing a shadow. In a raw white-plane test two unobstructed point lights should give red 1 and green 0.25 at normal incidence. With a blue sky, one frame gave **zero in both**. This is a possible one-sample Monte Carlo result. Denoising such a rare selection on a stationary surface spread old shadow edges and erased the moving silhouette.

Use a disjoint estimator for unpooled proposals ([D84, L1, D1](research-credits.md)). If the complete zero-radius analytic set fits within the candidate budget, directly evaluate it at the first hit and at a replaced mirror or straight-through receiver. Leave at least one candidate for remaining sources whenever there are any. Draw the latter from the conditional integer-ticket CDF with the corresponding inverse probability. Never feed the deterministic connections to the diffuse history. Keep actual visibility, transmission along sheets, material response and the optical throughput. The prior sample pool for textured panoramas, finite radius lights and the over-budget case retain their ordinary estimator.

This may trace one shadow per eligible analytic source plus one for a selected residual instead of at most one. It adds no complete path. A finite source still needs a penumbra. The two-light test covers both a blue sky and an empty suffix and checks the mean sky contribution.

The first LOD runs on both APIs refused an invalid frame sequence after a cut. The old local NRD bridge still forwarded the reset history counter. The bridge built from the current source (the per-integration counter in `cbb19a05`) passed the same cut on both backends. NRD's common settings permit restart but still expect a valid sequence after restarting ([D1, D84](research-credits.md)). No library or SDK was added to the repository.

On DX12 and Vulkan each, 18 targeted light-transport checks and 32 hybrid scenes passed, including the cut, full and masked traversal, and the reflected rail. The stage compilation check passed. Four path controls per backend stayed byte-identical at 1 and 4 SPP. In mirror_object_end the RGB error fell from 3.15 to 1.84 on DX12 and 3.09 to 1.85 on Vulkan. The worst 24×24 patch dropped from 49 to 8 on both. In omm_leaf_shadow error went from 5.74 to 2.04 and, with triangle alpha instead, from 4.71 to 0.66. In colored it fell from 1.04 to 0.31.

The sharper cast shadows exposed a separate faceted light terminator. In geometry_lod_switch after the cut, error rose from 2.02 to 2.15 despite a sharper projected silhouette. In water_entry_submerged it rose from 11.15 to 11.45. The wall-leak scene increased from 5.10 to 5.23 in the lit room, with no visible new bright patch in the unlit room. Check indirect noise and low-resolution geometry independently. The skinned object's floor still shows square bright patches.

## The shadow terminator on smooth meshes

The direct shadow in the LOD test improved outside the sphere, but the shading on the surface had dark steps along exact triangle boundaries. The same pattern crossed the submerged sphere. In a tiny unfiltered reproduction a smooth convex patch with an interpolated cosine of 0.144889 returned 0. The flat triangle faced away from the light and rejected the lobe even when the smooth front hemisphere included it. Neither a larger floating-point offset nor stronger temporal filtering addresses that disagreement.

At a camera receiver evaluate candidate importance on the smooth front hemisphere. For a selected front-facing light below the geometric horizon, test the actual vertex normals, transformed with the posed inverse transpose. Blend tangent-plane projections in barycentric coordinates ([D85](research-credits.md)). Use half of the displacement. On a small circular arc the convex tangent construction is twice the sagitta to second order. Reject non-positive displacement and require positive cosine for both the smooth vertex normal and the material normal. A normal map alone cannot lift a flat mesh. Preserve the original BSDF direction, distance and density. Trace visibility from the lifted position to the original endpoint. Apply the same correction to exact lights on the replaced receiver. Leave transmissive and thin back-lit surfaces alone.

This estimates the smooth surface only for the shadow connection. Visibility silhouettes still follow the actual triangles. The [earlier raster investigation](audits/temporal-coast.md) and [A8](research-credits.md) address related discontinuities. The Disney masking approach changes the light response and was not used. No external shader or kernel code was copied.

The raw convex test now passes with a real blocker, a flat control and both directional routes on the hardware and software tracers. Each API passed 12 focused tests and the 20-scene hybrid run. After the LOD cut the worst 24×24 patch fell from 28 to 20 and whole-frame error from 2.15 to 2.06 on each. The submerged view fell from 11.45 to 11.12 with peak patch 73 → 64. Its dark lower hemisphere still needs light transport within the surrounding medium. The mirror end pose has one more pixel past 64 (11 → 12) on each backend, without a new band or a change to the worst patch. The transparent leaf reflection and diffuse leaf control remained byte-identical.

## Illumination close to a triangular emitter

The [previous mesh-light work](experiments/bistro-hybrid-receiver-lighting.md) improved the probability of choosing an emitter. The room's ceiling and adjacent wall instead expose the conditional distribution *on* that emitter. The old area draw carries an inverse angular density proportional to area times projected cosine over squared distance. At a wall close to a large lamp a tiny area dominates the integral. Filtering a rare sample can spread it over many pixels.

The reproduction looks in a mirror at a white diffuse surface 0.05 units from an off-axis unit-radiance triangle. The triangle fills nearly half its visible hemisphere. Without postprocessing a 64 × 64 draw had mean 0.378 and peak 913.36 on the DX12 software tracer. That is a high-variance estimator, not an energy bound violation of the expected value. With uniform solid angle the estimator is bounded by solid angle over π here. Software and hardware both returned mean 0.486 and peak 0.981.

[Arvo, van Oosterom and Strackee, PBRT and Peters (D86)](research-credits.md) inform this independent implementation. Keep the light index, marginal weight and random dimensions. At a fresh secondary receiver let **a**, **b**, **c** be unit directions to the vertices and **t** the unit tangent from **a** toward **c**. Choose **e** on arc AC so the solid angle of ABE is the requested fraction of ABC. For half that target angle φ, the tangent of half the arc AE is

```text
(1 + a·b) sin φ / (abs((a × b)·t) cos φ − (b·t) sin φ)
```

Evaluate the ratio homogeneously and sample uniformly in the cosine from **b** toward **e**. Intersect the real plane to recover barycentrics for alpha, emission textures and the visibility endpoint. Use the reciprocal solid angle as the conditional density. Outside the stable range 0.0003 to 6.22 sr choose the original area sampler before looking at the random pair. No reroll, clipping of bright samples or new visibility ray. Leave camera-reservoir replay untouched because its sample point must stay fixed when changing receivers.

Against `f4d2f0e4` the 12 low-level tests and 23 affected hybrid scenes passed generation on each backend. DX12 / Vulkan mean RGB error in the room fell from 7.775 / 7.773 to 7.077 / 7.076. In the occluded room it fell from 4.599 / 4.601 to 4.131 / 4.130. All three mirror poses improved. The mid-pose worst patch fell from 11 / 12 to 6 / 6 and the bright cloud behind the sphere disappeared. DX12 still has 97 pixels over 64 instead of 68. The new crossings on both APIs lie in the single column of a high-contrast stripe at x = 801. The clear and water vitrines remain dark, with small mean regressions under 0.008. The sampling change cannot add a missing transport path.

## Rare energy on diffuse paths through a mirror

The stationary floor and back wall in `skinned_mirror_shadow` had large, isolated light disks. They followed the diffuse field, including the light reached by a diffuse ray after a *second* perfect reflection. The previous [indirect reconstruction](experiments/hybrid-indirect-surface.md) used sparse probes. The screen probe could be borrowed within a quad. Only one probe out of eight on average continued from its secondary hit, scaling contributions beyond it by eight. That roulette preserves the expectation but turns a rare sample into a coherent group of large values.

Use a white diffuse camera receiver, a perfect planar mirror and a unit-radiance square visible through that mirror. The reflected square has half extent 1.5 at distance 3. Its cosine-weighted projected solid angle divided by π is 0.23946. A single incoming direction returns at most 1. In the unfiltered DX12 control the mean and maximum were 0.21864 and 7.92. They become 0.23722 and 0.992 on the independent receiver path. This low-level regression reads the input to denoising and does not score the PNGs.

Consulted [D87, D2, D5, D35, G2, H1, A7 and A18](research-credits.md). The independent implementation keeps the split cascade for world-space reconstruction. RELAX receives a separate sample per diffuse receiver in range. Evaluate the existing bounded extension for every live probe. Continue to compensate the separate sheet proposal only if it was actually used. Gather demodulated diffuse energy across a rotated low-discrepancy disk before handing it to the denoiser. Use its existing spatial support, at most the projected cell width in pixels. Reject invalid distances, nonlocal records and incompatible receiver planes. Preserve the center ray's distance. This is biased spatial reconstruction at finite sampling rates. It adds work for probe rays, their continuations and corresponding visibility connections. No extra history or additional full camera paths.

### Isolation runs

RTX 4090, DX12, same 1080p hybrid snapshots, 8192 SPP Cycles references. Starting at `f7f73bb8`, repeated across the terminator fix and D86 because that changed both the sampling variance and incident signal. Error numbers below are local measurements. No performance claim.

- Sampling every continuation reduced the skinned mirror mean error from 3.14 to 2.18. Using only the world grid reached 2.04 but lost local support and worsened `bounce` from 4.60 to 5.68. Dense independent probes with continuations alone reached 1.84 but the room remained at 7.89.
- A small square prefilter on sparse probes spread the near-emitter outliers in the room from 2 to 574 pixels over 64. A first solid-angle control accidentally bypassed the mesh-only variant. After correcting that guard the control reached 5.95 and one such pixel. The underlying angular sampling correction was verified and committed separately as D86.
- Temporal Z++ probe anchors with shared directions gave 3.53 on the mirror. [The earlier Z++ measurements](experiments/jade-zpp.md) were for another estimator. Four antithetic samples per anchor gave 1.63. A disk gather with sparse probes gave 1.87, and with four correlated directions 1.53 but retained a shared first distance. Keep one real direction and distance per RELAX receiver. A separate control that changes AO also affects object contacts and is excluded from this comparison.

Against `9374659a`, both backends went from 3.11 to 1.54 on the skinned mirror. Worst patch error fell from 56 to 26. The room went from 7.08 to 6.11, the shelf from 4.13 to 3.01 and the wall-leak control from 5.23 to 3.66. The latter's unlit side remained black. DX12 after the LOD cut improved from 2.06 to 1.23. Hard-shadow error increased from 0.400 to 0.401. The bright floor disks are gone but low-frequency residuals remain, especially in the reflected floor. The narrow dark line of floor behind the mirror remains washed out. DX12 pixels exceeding 64 in the whole frame increased from 2,189 to 2,387 while those exceeding 16 fell from 116,781 to 13,518.

The 18 focused low-level checks passed on both DX12 and Vulkan. Regenerated 22 hybrid cases per API including the three LOD stages, glass and mirror controls, diffuse and thin material interactions, and shadow/volume isolation.

## Occlusion of local diffuse paths

An individual ray has already tested its own visibility. A trilinearly interpolated direction from a nearby world cell can miss local blockers. Tileink previously darkened the sum of these two estimates with the same horizon visibility. Apply the near-field correction only to the interpolated field, then combine it with the traced estimate using the original weights. The existing confidence factor stays on the field. Direct illumination, the explicit AO view and the separate contact ray keep their old interpretation. The shared and separate denoising paths use the same expression. This follows the distinction between observed directions and visibility of interpolated light in [H3, H1, D88](research-credits.md). The combination is derived locally.

In the two-plane control a near step is visible to the camera only. It cannot shadow the secondary reflector, which fills the hemisphere. With no sampled sky the renderer correctly reported no reservoir filter, so that configuration did not exercise the intended RELAX input. The retained test includes a uniform sky and records the active backend. With a nonzero horizon radius the input in the contact strip had fallen from 1.010 to 0.661. After the fix it was 0.999. The small residual comes from the world-space support. The existing corner and grazing-angle tests independently check that contact darkening remains visible in the AO view.

With `4428cb23` as baseline, 12 low-level checks and 19 hybrid scenes per API passed on DX12 and Vulkan. Room MAE fell from 6.113 to 4.886 / 4.885 respectively, with the worst patch falling from 44 to 26. Bounce fell from 3.008 / 3.007 to 2.559 / 2.558. No changed capture increased mean error by 0.01. The skinned mirror improved in mean and patch error but its small floor gap still lacks occlusion. The DX12 count above 64 rose from 2,387 to 2,760 pixels there. Track that geometry separately. Neither a reference nor a path-traced output was replaced.
