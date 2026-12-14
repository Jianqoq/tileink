# Renderer lifetime and motion review

The review covers the 105 files between `b80d1593` and `59481bf9`. It follows the CPU recording, queue acceptance, fence, readback and reuse paths. Source review and GPU tests have different coverage. The native checks here target DX12 and Vulkan on Windows. Metal hardware verification remains outstanding.

## Standards

The repository requires correct semantics and focused edge cases. Three violations were reproduced.

* **High**. In `upscale.hlsl`, transparent coverage encoded as `(1,0,0,0)` over opaque depth selected motion slot 255. This could address an absent transform or a different object. Check validity before decoding the slot. The regression uses a short table and a table with a moving object 255, including a valid opaque control.
* **Medium**. The indexed virtual geometry branch in `pbr.rs` used exact triangles for Warp while computing depth and object IDs at the selected detail level. A rigid corrugated sheet intersecting a deforming quad produced 1,414 inconsistent pixels in the failing Vulkan run. Warp now uses the same cut. The test compares both surfaces pixel by pixel.
* **Medium**. The indexed page cache expired requests by creation time. A continuously requested page could repeatedly lose the result of a slow decode. Expiry now uses the last demand, including frames that exhaust the upload budget. The delayed-channel test also checks that hidden pages release their reservation.

Two maintainability observations came out of the review.

* The transient texture pools both use a 128-entry, 64 MiB FIFO. DX12 measures allocation size on the device and retains the copy layout. Vulkan owns a view and must invalidate its layout before reuse. The review keeps these backend-specific ownership paths separate.
* A reconstruction session's `rr()` predicate included standalone super resolution. The new `uses_ngx()` name describes the shared binding and resource state contract for both DLSS modes.

## Spec

The checks here follow the requested resource lifecycle, synchronization and memory review. The independent specification review did not finish. The following checks were completed locally.

* **High**. Discarding an image submission left its device leases resident for the rest of a long-lived context. After dropping eight images, retaining one and waiting for a subsequent upload, DX12 still reported nine pending submissions. The adapter now queues surrendered tickets without calling the driver from a destructor. Submission and explicit completion poll their fences, returning only completed resources to the pools and skipping abandoned pixel copies. The regression requires one pending live image, verifies its original pixel after the overwrite, then requires an empty queue. Inactive contexts still need a subsequent queue operation or destruction to reclaim unused work. Polling a live receipt never surrenders its output.
* **Medium**. A camera cut must agree across depth, surface identity and motion. The intersecting-surface regression above covers the previously inconsistent indexed path. Light-space shadow draws have a different camera and remain separate.

An additional pressure test drops the initial atlas recording before acceptance. A retry uploads every pinned root, then a subsequent accepted frame reuses identical pixels with zero new upload bytes. There was no defect in that path.

## Regression coverage

The two review passes identified four distinct defects. The indexed motion mismatch appears in both passes. The following release tests passed on both DX12 and Vulkan.

| Invariant | Regression test |
| --- | --- |
| A reactive pixel has no rigid motion slot | `reactive_transparency_does_not_borrow_object_255_motion` |
| Indexed motion and depth use the same camera cut | `indexed_deformation_matches_camera_cut_at_intersections` |
| Pending page reads survive while requested | `late_reads_survive_continuous_demand_and_expire_when_hidden` |
| Abandoning an output releases only its own completed leases | `abandoned_submissions_retire_without_stealing_live_readbacks` |
| A cancelled upload cannot mark roots as resident | `abandoned_first_upload_retries_every_root_before_reusing_atlas` |

See [the measured workloads](../geometry-performance.md#streamed-material-specialization-and-shared-page-budgets) for image comparisons and the limits of the memory counters.
