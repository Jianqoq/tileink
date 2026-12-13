# Native scene stress measurements

Tested on Windows with an RTX 4090. Run `cargo run --release --example scene_stress -- 100000 crowd 64` or add `--no-default-features --features vulkan` before the example option. Arguments are instance count (1–100000), workload and independent pose count (1–256). Use the same adapter for both builds. Validate separately with `TILEINK_TEST_VALIDATION=1` and the Vulkan validation layer installed.

Each 1280 × 720 run uses a directional shadow, indirect visibility, four warm frames and 15 serialized samples. The suite warms the GPU with 50,000 crowd instances before the first row. The base mesh is one triangle. Layered uses the same triangles and 16 mapped materials with clearcoat, sheen, iridescence and anisotropy. Crowd uses those materials on six-joint, 72-triangle characters with a torso morph. One compute submission updates each shared pose every frame. A 100,000-character run submits 7.2 million triangles before culling per geometry pass. It does not evaluate 100,000 independent skeletons.

Times are medians in milliseconds. Submit includes host work through the last submit and can include queue backpressure. GPU sums device timestamps, including the pose portion. Wall includes waiting for completion. The intervals overlap. MiB is the driver usage change after submitting warm frame four relative to the empty context. It is a sample, not an allocation total or a peak. Clock samples taken after each main run reported P0 and 10,501 MHz memory.

| API | Workload | Instances | Poses | Submit | GPU | Pose GPU | Wall | MiB | Core MHz |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| DX12 | base | 10000 | 0 | 3.418 | 0.298 | 0.000 | 3.928 | 25 | 2670 |
| DX12 | base | 50000 | 0 | 14.687 | 0.882 | 0.000 | 16.080 | 49 | 2670 |
| DX12 | base | 100000 | 0 | 29.784 | 1.613 | 0.000 | 32.454 | 81 | 2670 |
| DX12 | layered | 10000 | 0 | 3.333 | 0.627 | 0.000 | 3.993 | 25 | 2520 |
| DX12 | layered | 50000 | 0 | 14.696 | 1.421 | 0.000 | 16.160 | 49 | 2520 |
| DX12 | layered | 100000 | 0 | 29.102 | 2.292 | 0.000 | 31.733 | 81 | 2520 |
| DX12 | crowd | 10000 | 64 | 15.325 | 13.905 | 0.425 | 28.194 | 44 | 2520 |
| DX12 | crowd | 50000 | 64 | 25.644 | 22.196 | 0.425 | 45.850 | 80 | 2670 |
| DX12 | crowd | 100000 | 64 | 39.039 | 26.363 | 0.425 | 62.420 | 128 | 2670 |
| DX12 | crowd | 10000 | 256 | 51.041 | 21.459 | 1.675 | 72.446 | 88 | — |
| Vulkan | base | 10000 | 0 | 2.831 | 0.311 | 0.000 | 3.399 | 26 | 2670 |
| Vulkan | base | 50000 | 0 | 13.380 | 0.933 | 0.000 | 14.823 | 50 | 2670 |
| Vulkan | base | 100000 | 0 | 27.351 | 1.694 | 0.000 | 30.021 | 82 | 2670 |
| Vulkan | layered | 10000 | 0 | 3.895 | 0.679 | 0.000 | 4.795 | 26 | 2520 |
| Vulkan | layered | 50000 | 0 | 14.177 | 1.503 | 0.000 | 15.701 | 50 | 2520 |
| Vulkan | layered | 100000 | 0 | 27.344 | 2.443 | 0.000 | 29.985 | 82 | 2520 |
| Vulkan | crowd | 10000 | 64 | 3.979 | 10.323 | 0.495 | 13.852 | 54 | 2520 |
| Vulkan | crowd | 50000 | 64 | 13.717 | 18.043 | 0.480 | 30.703 | 102 | 2670 |
| Vulkan | crowd | 100000 | 64 | 26.348 | 22.508 | 0.483 | 46.133 | 166 | 2670 |
| Vulkan | crowd | 10000 | 256 | 9.045 | 11.576 | 1.898 | 18.313 | 114 | — |

## What to optimize first

* Static workloads are host-bound. Doubling the last 50,000 instances roughly doubles submit time. The next experiment should cache immutable draw records and update changed transforms only.
* Layered shading adds less than 1 ms GPU at 100,000 here. These triangles cover few pixels. Test a close-up before extrapolating to a full-screen material.
* Crowds drive up GPU time even with fixed pose count. Pose evaluation is under 0.5 ms in the 64-pose runs. Profile geometry, shadows and tiny-triangle coverage before changing skinning arithmetic.
* Increasing 10,000 characters from 64 to 256 poses adds 35.7 ms submit time on DX12 and 5.1 ms on Vulkan. Batch poses into fewer submissions and measure again. The sampled additional memory grows by 44 and 60 MiB respectively, so pose sharing also matters to residency.
