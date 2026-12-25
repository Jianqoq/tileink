# Temporal rendering and streamed coasts

[Paired DX12 and Vulkan measurements](../coast-performance.md) cover throughput, memory, static error and motion for all nine stages.

## Standards

- The DX12 deformation path can feed the same posed buffer to two acceleration-structure operations. Track unique GPU addresses when inserting the state transitions. The refit regression checks rendering and device validation. Previous and next poses still have distinct lifetimes.
- An accepted temporal frame rotates private object IDs. A rejected frame leaves their order intact. Thin geometry uses one-pixel placeholders when disabled. TSR rotates its native unsharpened color independently from the display and its four detail sites.
- The DX12 compute path previously lowered variable indexing in the illumination shader into 28 thread-local array allocations in the inspected DXIL. Explicit lane selection removes those allocations on that build. The dedicated allocation difference is measured at the process level. Driver memory allocation is opaque, so this is not a portable bound.
- DX12 and Vulkan retain separate acceleration structure commands and failure paths. Duplicated high-level policy should be avoided. The Windows runs do not validate Metal.

## Spec

1. Shadow LOD selection uses the shadow tile extent, the camera and the reflected view. A low-resolution main view must not force detail loss on a higher-resolution shadow. Authored glTF levels compare resolved material slots, including implicit materials. Temporal junctions fall back to the integrated sample, unsupported locks decay, page corners share the minimum neighbour weight, and sun-ray crossings include steep blockers.
2. Temporal coverage and resource reuse are described in [Temporal stability](../temporal-stability.md). GPU times include the viewport passes. A lower peak committed allocation need not reduce GPU duration.
3. TSR is opt-in. Earlier attempts sharpened a raw jittered cross and let the output re-enter native history. The regression uses different input samples at a stationary converged pixel, checks the stored sites and verifies the unsharpened result. The final variant reprojects the native stencil. Four subpixel histories per pixel cannot recover an object absent from every input sample.
4. The shadow directory retains surviving slots when demand changes. `fine_pages` requests 8 × 8 logical cells per split with the compact slot budget. A larger slot budget uses 4 × 4. Ambiguous page membership invalidates conservatively. SMRT uses adaptive sample counts and local variance filtering. The single-depth representation still misses hidden blockers.
5. Streamed geometry checks parent activity before projection. A guard band separates the LOD decision from the jitter phase. Stable motion identifiers stagger refinements conservatively. Tiny triangles are rejected before constructing edges when quantized bounds cover no sample. This work does not add a vendor mesh shader, replace the complete hierarchy, or create a separate foliage rasterizer.
6. Probe visibility compares axial travel with directional depth moments before combining directions. This stops one open direction from overwhelming the blocked direction at a wall. A change in depth invalidates stale radiance during temporal reuse. The existing finite-bounce solver remains an approximation.
7. The water footprint fades unresolved wave bands and retains slope variance for rough reflections. Cloud lighting includes a broad secondary lobe and the atmosphere includes bounded secondary scattering. Neither is a complete multiple-scattering transport solution. Wave animation contributes to raw temporal differences.
8. [Replay methodology](../quality-replay.md) defines reference generation and alert thresholds.
9. [Headland](https://github.com/Jianqoq/tileink/blob/0a055ce01454643c79a48ec3616212f798aa0d37/games/headland/README.md) uses authored streaming tiers. Its shoreline experiment compares all scans against near scans plus shelf proxies. The comparison keeps the additional renderer LOD cut disabled on both sides.

## Curved receivers

The ranger exposed a shadow terminator. Disabling TAA or virtual pages retained the large steps. Disabling shadows removed them. Extra tessellation shortened the steps, with fine discontinuities still visible. This is the interaction between faceted shadow geometry, the smooth shading normal and the extrapolated depth of neighbouring taps. A temporal filter cannot correct this source error.

For a smooth convex receiver, estimate curvature from the directional changes of the interpolated mesh normal and world position. Multiply by world units per shadow texel to obtain dimensionless bend. With incidence cosine c, use c / (c² + 2 bend) near grazing angles. This is an independent approximation to bound local tangent extrapolation. By itself it introduced speckled self-occlusion. An angle-dependent sampling offset along the normal, capped at 1.5 texels and 20% of the local radius, addresses that failure. The shader computes the scale separately for the parent and fine page. Hard and planar receivers retain the exact plane slope. Existing visibility-buffer triangles with unavailable same-primitive normal gradients stay on the plane path. Contact shadows, water, and ray intersections keep their own tests.

The correction is specific to raster sun shadows and can miss concavities. Large normal offsets can cause light leaks. The PCF radius does not determine geometric fidelity. [Epic's explanation](https://dev.epicgames.com/documentation/unreal-engine/virtual-shadow-maps-in-unreal-engine?application_version=5.9) and [Blender EEVEE's normal offset](https://docs.blender.org/manual/en/5.2/render/eevee/object_settings/object_data.html) describe related trade-offs. [Disney's shading-function correction](https://disneyanimation.com/publications/taming-the-shadow-terminator/) changes light response, which this path leaves untouched.

## Height fog and the sea horizon

A zero-energy control exposed RGB (179, 199, 214) just below the horizon. A fixed ambient term was illuminating the medium in darkness. Sky pixels also returned before the fog pass, and the last water blend mixed an unattenuated horizon back into fogged water. More temporal filtering could not reconnect those paths.

The shared height-fog shader integrates extinction from the camera to a surface or a distant background. Density decays exponentially with height. Evaluate the integral from the denser endpoint, with a series expansion for near-horizontal rays. Four samples of the precomputed diffuse environment approximate upper and lower hemispheres. The sun or moon supplies a separate angular scattering term. When shadows are active, stratify samples by lost transmittance so a long sightline still resolves nearby occluders. Fog the sea after its horizon blend and the sky before compositing partial pixel coverage. The prefiltered environment is available for foreground fog even if background alpha must stay zero.

This corrects a shared rendering error. No time of day, model, camera or scene-specific color enters the fix. It is still a horizontally uniform, single-scattering layer with a 20 km local integration limit and one primary shadowed direction. It does not model drifting density pockets, light shafts from emissive windows or volumetric multiple scattering. Underwater absorption remains separate.
