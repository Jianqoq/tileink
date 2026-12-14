# Large scene readiness

Scope is the 67 files in `git diff 59481bf9...9975abb9`. Both reviews used AGENTS.md and CONTRIBUTING.md. The behavior review also used the prior geometry, shadow, reconstruction and diagnostics requirements.

## Standards

1. **High.** The host in `pbr.rs` retained casters for the camera, sun and mirror but omitted the six faces per local source in `rig.rs`. With a point light facing an offscreen object the host and indirect atlases differed in 10,000 coverage pixels. Test `gpu_visibility_matches_host_for_layered_materials_and_shadow_pages` exercises that case.
2. **Medium.** `set_ray_budget` accepted distances smaller than the hardware query origin cutoff of 1e-8 world units. Hardware queries require a nonempty range.
3. **Maintenance.** `pbr.rs` and `indirect.rs` encoded stage parameters separately. The latter omitted the matching-depth flag and missed an early fragment rejection in the shader.

## Spec

1. **High.** A single paged mesh disabled the ordinary indirect plan for every instance, including meshes outside the view. The global visibility flag did not expose this distinction.
2. **High.** A rigid movement invalidated both the ray reconstruction and ordinary TAA histories. Repeating the first jitter sample makes the camera accumulation ineffective.
3. **Medium.** A Studio geometry diagnostic cached a second mesh indefinitely and allocated it even for surfaces excluded from the preview.

The standards review found two correctness defects and one maintenance issue, led by missing local casters. The behavior review found three issues, led by mixed-scene visibility and motion invalidation.

## Dependencies

On 2026-12-14, all 78 open default-branch Dependabot entries referenced the website lockfile. Matching the exact installed package names, including scopes, and checking all copies against the reported semver ranges found no matches in this branch's lockfile. This comparison does not cover unrelated advisories.

## Disposition

The host tests all relevant local faces and retains the finest selected caster. The offscreen point-light case now agrees over the entire atlas. Invalid ray intervals are rejected before recording. Immediate and indirect paths share stage flags. Rigid motion preserves compatible camera history and independently resets the denoiser.

Two performance limitations remain. With a positive LOD error, the presence of paged geometry still disallows the whole-scene ordinary indirect plan. GPU traversal continues to serve the streamed cut, so a GPU visibility flag alone does not imply indirect ordinary meshes. The geometry Inspector can also retain an auxiliary diagnostic mesh for the lifetime of an imported primitive. Factor these into memory measurements after inspecting a large model. Neither fast path should be forced without verifying mixed-material draw ordering, separate viewport lifetimes and residency changes.
