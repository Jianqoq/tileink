# Hybrid rebuild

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
