# Rendering audit of 267a3158

The scope was the 93 files changed by `git diff 9975abb9...267a3158`.
The review used AGENTS.md, CONTRIBUTING.md, the native contract, the
previous large-scene requirements and the [performance report](../large-scene-performance.md).

## Standards

1. **High.** The hybrid ray history used transient mesh IDs and BLAS
   addresses. Updating alternating poses could repeat the first camera
   jitter even with stable surfaces.
2. **High.** Each refitted pose caused a new ray upload and also discarded
   the probe field. With one sweep per frame the second bounce never arrived.
3. **Medium.** Streams submitted a GPU position readback before deciding
   whether the chosen material participated in opaque ray transport.
   Duplicated eligibility checks could disagree on variants and overrides.

Three findings. Repeated jitter resets affected the entire moving view.

## Spec

1. **Dynamic indirect light.** Repeated mesh replacement prevented
   multi-bounce convergence.
2. **Skinned rays.** A material signature included physical addresses
   and depended on the traversal order of the object tree.
3. **Ray participation.** Disabling a material still incurred the cost
   of deforming its ray mesh and waiting for the host.
4. **Resource dependencies.** Only reconstruction output 8 was considered
   written, losing NRD shadow and diffuse producers in the profiler.
5. **Paged shadows.** The CPU assigns physical slots. One unbounded
   deforming caster invalidates the entire cache.
6. **Geometry streaming.** The backing file is temporary. Cold loading
   still needs the original mesh and the initial partitioning pass.

Six findings. Loss of indirect lighting on animated scenes had the largest
impact on the lighting requirements. No unrelated expansion was found.

## Disposition

The first four behaviors are covered by regression tests. Stable source
IDs control probe history independently of BVH upload IDs. TAA compares
a multiset of source IDs and transport colors, so reassignment of a
physical address can no longer invalidate the primary camera sequence.
Ray history is still reset. Material selection is shared between
deformation and submission. Profiling now follows the active NRD output
mask and keeps the separate NGX layout. The two remaining limitations
are relevant to page invalidation and cold streaming measurements.

On 2026-12-14 the 80 open Dependabot alerts on the default branch all
referred to the website lockfile. Comparing every locked copy in this
branch against the package names and reported semver ranges found zero
matches. This comparison does not cover other advisories.
