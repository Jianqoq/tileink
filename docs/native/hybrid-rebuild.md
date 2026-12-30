# Hybrid rebuild

[3D rendering overview](../../src/native/scene3d/render-pipeline.svg) · [Hybrid frame diagram](../../src/native/scene3d/hybrid-pipeline.svg) · [Signal routing and source files](../../src/native/scene3d/README.md) [H21]

## Recovery points

The last integrated hybrid is [5f6dc376](https://github.com/Jianqoq/tileink/commit/5f6dc3767a33ba4513e7696dc31df8be1c0e21c6). The first child on `codex/hybrid-rebuild` is the empty checkpoint. A new branch created at that child starts with the public settings, device interfaces, tests and reference images. Its render call returns an error, leaves the target alone and exposes no report or linear image. To undo the removal itself, revert that child on a clean branch based on the checkpoint. To start over from the checkpoint later, branch there without resetting shared history.

The checkpoint removes the hybrid frame implementation, lighting programs and shader algorithms. Software BVH traversal, geometry access, visibility, OMM, material APIs and the optional reconstruction adapters stay available as engine infrastructure. The adapters and the internal tests in frame, program and probes have no implementation to link to in the empty commit. They are retained for reconnection. External tests stay registered. Rendering tests cannot pass at the empty checkpoint. The files in `tests/transport_quality` at this point are the old outputs, including 68 immutable Cycles references. No reference is regenerated as part of the reset.

Before removal the three `hybrid_split_` integration cases passed on DX12 and Vulkan on the development machine. They check transport, continuity and parallel receivers. They do not prove that a particular hierarchy or sampling distribution was used. The old [experiment index](experiments/README.md) and [snapshot review](snapshot-review.md) remain historical evidence.

## Signal ownership to verify

- The G-buffer supplies identity, geometry and material information. Direct lighting owns light sampling, probability correction, visibility and reuse [H6]. A dedicated directional emitter is excluded from the reservoir whenever enabled.
- Only a single light's penumbra belongs to SIGMA. RELAX and REBLUR consume radiance with their respective hit-distance conventions [H7]. Screen contact visibility can narrow visibility for the same source. Ambient occlusion describes a different integral [H3, H8].
- The indirect path must expose the actual world-space Split Radiance Cascades result [H1, H9]. Check allocation, interval boundaries, direction coverage and interpolation independently. A camera-space previous lighting image is not a substitute for the interval hierarchy. Temporal caching and multiple scattering are separate choices.
- Reflections need screen and world query agreement [H2, H8]. The final image gets one reconstruction step. The tests also request individual layers without final AA.

The bracketed IDs refer to the [research register](research-credits.md). These are design constraints for an independent implementation. They are not measurements of a replacement.

## First renderable checkpoint

The [first image sweep](experiments/hybrid-rebuild-v1.md) records this branch before any follow-up fixes. See [frame.rs](../../src/native/scene3d/sampling/scene/hybrid/frame.rs) for recording order and [program.rs](../../src/native/scene3d/sampling/scene/hybrid/program.rs) for resources. This revision is experimental. The integrated branch remains separate.

1. Validate the target and reconstruction settings. Resolve geometry visibility by rasterization or camera queries and bind the hardware or compute traversal interface. Reuse the engine's scene, motion, texture and lighting infrastructure [H4, H10, H16].
2. Write the G-buffer and a fresh reservoir of canonical light samples. Reproject compatible prior proposals and merge spatial neighbors before visibility [H6]. A designated directional source is evaluated separately. With no designated analytic light and the default key selection, an eligible baked Daylight disk supplies this signal [H30]. A finite angular size enables single-emitter filtering. Contact visibility can only reduce this emitter's visibility. The ambient occlusion image is diagnostic [H3, H7, H8, H20]. For a smooth opaque receiver facing a light across a convex facet, [the visibility origin can move outward](experiments/hybrid-rebuild-v1.md#smooth-shadow-terminators) while preserving the sampled light endpoint [H22].
3. All remaining primary lights share the reservoir, including delta sources. Evaluate visibility for the selected sample at the receiver. Filter demodulated direct diffuse radiance with REBLUR by default, then restore the material response. RELAX remains selectable and the spatial filter provides the SDK fallback. Add direct glossy radiance separately. If the baked Daylight disk is the key, primary proposals sample the residual sky. The camera background, indirect lighting and optical paths use the complete panorama [H6, H7, H12, H18, H30, H33].
4. Clear and allocate sparse probe records, distribute R2 directions with one shared frame shift, trace from actual surface points, deposit interval radiance and transmittance, merge coarse to fine and convolve for surface lookup [H1, H9, H13, H14]. Spatial levels follow the projected pixel footprint. A ray deposits its full remaining result at the last allocated ancestor [H26]. A secondary hit can sample lighting. Fresh mesh-light connections draw in solid angle when the emitter geometry permits it, with the same density for competing reflection paths [H29]. The first rough reflection evaluated by a diffuse probe includes a finite angular footprint [H27]. There is no persistent probe cache or iterative diffuse feedback in this revision. This signal stays outside NRD.
5. Compose the base layer. Resolve reflection using a screen-space candidate and scene traversal on a miss. Follow dielectric continuations separately. Integrate in-scattering and transmittance along bounded homogeneous medium segments [H34]. Filter eligible reflections with REBLUR when enabled. Add reflection and transmission at composition [H2, H8, H11, H12, H17].
6. Select one reconstruction path, which can also be disabled. Display conversion uses the shared output stage. Diagnostic views are separate from the final composite [H5, H15].

The optional native runtimes are external dependencies. No third-party SDK binary or sample source is included. The new algorithms are independent implementations. See the [credits](research-credits.md) for source boundaries.
