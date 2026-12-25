# Native renderer review before interactive integration

The baseline was the local renderer work on top of `93529ce4`, including untracked modules. Two independent reviews covered the work through 1.0. The algorithm selection for 1.x is outside this review. Line numbers refer to the pre-review snapshot.

## Standards

- **High** — `src/native/graph.rs:190–198,235–238`. Comparing each import only to earlier imports lets a clone of a persistent output bypass feedback checks on the next frame. Writing that output before reading the nominally independent input violates the correctness rule in AGENTS.md and the texture-exchange contract.
- **Medium** — `src/native/graph.rs:194`, `src/native/scene3d.rs:239–241`, `src/native/runtime/compute/persistent.rs:34–37`. Pairwise import checks and repeated linear searches through the batch do quadratic work as independent material count grows. AGENTS.md calls for avoiding repeated work. Index live allocations and test a multi-material workload.
- **Medium, design judgement** — `src/native/scene3d/lighting.rs:175–187,225–228`. Coupling the pipeline and full-screen attachments to the visible texture count causes allocation churn at frustum boundaries. Separate the binding plan from size-dependent storage. The review itself did not measure the cost.

## Spec

- **P1** — ROADMAP.md line 130 requires rejection of unhandled texture feedback. Separate Vulkan imports of one host image receive independent state objects. The batch checked state pointers and then resource IDs. An aliased input and output could pass both checks. Reject independent wrappers of a live native allocation while accepting clones of one wrapper.
- **P1** — ROADMAP.md line 109 requires handling illegal read/write aliases. A callback can retain a persistent output on frame one, then import it on frame two. An earlier pass overwrites the value needed by a later copy. Validate imports against reused storage before submitting any pass.

Standards had three findings, highest severity high for persistent output feedback. Spec had two P1 findings, covering duplicate native imports and feedback across frames.

## Resolution

The five findings above resulted in three changes.

- Validate imports against both native allocation identities and persistent outputs retained from earlier frames before recording a pass. Clones share an import. Independent wrappers for a live allocation are rejected. Regression coverage lives in `tests/render_graph.rs` and `src/native/runtime/tests/interop_gpu.rs`.
- Index the active resources in each batch. This removes repeated scans as the number of material textures grows. The [viewer verification notes](https://github.com/Jianqoq/tileink/blob/0a055ce01454643c79a48ec3616212f798aa0d37/viewer/README.md#verification) give the workload, timing method and results.
- Rebind transient passes when the visible material count changes. The HDR target and size-dependent attachments survive. The `changing_material_count_keeps_hdr_storage` test covers this behavior.

The subsequent [layered material implementation](surface-materials.md) has separate tests for map transforms, transparency, transmission and view-local reconstruction. The review above describes the earlier renderer.
