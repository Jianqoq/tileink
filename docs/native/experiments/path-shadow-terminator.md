# Smooth shadow terminators in path tracing

The fixed scene and pose in `atmosphere_day` show a stepped boundary on the diffuse ball at native 1 and 4 SPP. The `grazing_sun` and `grazing_point` snapshots reduce the case to two triangles on a short convex arc plus a disconnected fin in the same mesh. Both had already entered the snapshot gallery for the [hybrid visibility correction](hybrid-rebuild-v1.md#smooth-shadow-terminators). They reuse the existing Cycles 8192 SPP denoised references.

The path shader formerly discarded an opaque light candidate when the sample was below the flat triangle, even if the interpolated vertex normal faced the light. Its direct BSDF also classified such a direction as the back hemisphere. Adding a ray epsilon cannot bring back a rejected candidate, and removing the rejection alone exposes the neighboring triangles to self-shadowing.

Phong tessellation projects barycentric points onto vertex tangent planes. Hanika uses a related model for estimating a shadow-ray departure from a smooth patch. Tileink adapts its own prior hybrid implementation. A positive displacement from posed vertex normals validates the selected light sample when the shading normal faces the light and the flat face turns away. The validation excludes transmitting closures and rejects constant normals, inward curvature and numerical noise. The tangent extrapolation is halved for the local short-arc model. The original camera hit, sampled light endpoint and sampling density are retained. The explicit light connection accepts an outward smooth surface response. Continued BSDF paths keep their geometric hemisphere. Thus the corrected directions have zero competing continuation density in MIS. The finite visibility ray still ends at the sampled point and can hit other triangles, including blockers belonging to the same instance. [Boubekeur and Alexa, 2008](https://perso.telecom-paristech.fr/boubek/papers/PhongTessellation/), [Hanika, 2021](https://jo.dreggn.org/home/2021_terminator.pdf).

Cycles documents the geometric offset separately from the optional shading attenuation. The DirectX ray tracing precision analysis explains the distinct problem of offsetting floating-point error at a computed triangle. PBRT 4e §2.2 describes the support condition for MIS. This implementation adapts Tileink's existing hybrid work and uses no external shader code. The geometric approximation only corrects direct connections and can affect the exact placement of very close shadows at low-resolution curved surfaces. [Cycles object settings](https://docs.staging.blender.org/manual/en/latest/render/cycles/object_settings/object_data.html), [Cycles direct lighting](https://github.com/blender/blender/blob/main/intern/cycles/kernel/light/sample.h), [Cycles surface shading](https://github.com/blender/blender/blob/main/intern/cycles/kernel/integrator/shade_surface.h), [van Antwerpen, 2023](https://developer.nvidia.com/blog/solving-self-intersection-artifacts-in-directx-raytracing/), [Pharr, Jakob and Humphreys, 2023](https://pbr-book.org/4ed/Monte_Carlo_Integration/Improving_Efficiency), [research credits H22 and H28](../research-credits.md).

## Verification

The low-level reproducer renders a 17 × 17 linear image with one analytic light at a time. It distinguishes an adjacent facet from a separate blocking triangle in the same mesh. It also checks a tilted constant normal with no curve, a close blocker, a low blocker intercepting the point-light connection only, and a blocker past the point light. At the unobstructed curved receiver the analytic Lambertian response is 0.14121354. DX12 with the baseline path shader returned 0. The low-level baseline is the path shader at `5cee3fe6`. The earlier PNGs were separately preserved before the new capture.

Both DX12 and Vulkan passed the new low-level check and the existing thin backlighting check with the fixed shader. The DX12 low-level runs loaded the system SDK 616. No timing comparison was performed.

### Snapshots

The two release capture runs rendered 36 images across nine scenes at native 1920 × 1080 with RR F, six secondary bounces and path roulette. Each run includes 1 and 4 SPP. Eight images from the hard-shadow and thin-backlighting controls are pixel-identical. The two capture loops exercised the production path on DX12 and Vulkan. DX12 loaded SDK 616. A rerun with the preserved pre-fix DX12 executable reproduced all six prior PNGs for `atmosphere_day`, `grazing_sun` and `grazing_point` byte for byte. Vulkan compares against its earlier tracked PNGs. The Cycles references were used as recorded.

Values below are full-image mean absolute RGB differences from Cycles in 8-bit channel values. Every pair is previous → fixed.

| Scene | DX12 1 SPP | DX12 4 SPP | Vulkan 1 SPP | Vulkan 4 SPP |
| --- | ---: | ---: | ---: | ---: |
| atmosphere_day | 1.0559 → 1.0525 | 0.9436 → 0.9366 | 1.0548 → 1.0532 | 0.9433 → 0.9371 |
| atmosphere_horizon | 0.9702 → 0.9695 | 0.8116 → 0.8093 | 0.9704 → 0.9679 | 0.8108 → 0.8098 |
| atmosphere_haze | 0.8316 → 0.8249 | 0.5634 → 0.5623 | 0.8315 → 0.8250 | 0.5628 → 0.5621 |
| grazing_sun | 6.2176 → 0.2481 | 6.2307 → 0.2606 | 6.2188 → 0.2479 | 6.2317 → 0.2605 |
| grazing_point | 5.1088 → 0.2685 | 5.1049 → 0.2641 | 5.1073 → 0.2684 | 5.1054 → 0.2639 |
| hard | 0.2843 → 0.2843 | 0.1960 → 0.1960 | 0.2832 → 0.2832 | 0.1958 → 0.1958 |
| leaf_back_light | 0.2453 → 0.2453 | 0.1490 → 0.1490 | 0.2457 → 0.2457 | 0.1490 → 0.1490 |
| water_entry_submerged | 1.7428 → 1.6807 | 0.8214 → 0.7341 | 1.7457 → 1.6753 | 0.8264 → 0.7376 |
| skinned_mirror_shadow | 0.7300 → 0.7308 | 0.5826 → 0.5812 | 0.7284 → 0.7267 | 0.5826 → 0.5842 |

On the daylight ball, columns [1100, 1330) and rows [510, 776) cover the visible steps. Following the earlier hybrid inspection, compute the interpolated 20% luminance crossing in each row and take the maximum changes between adjacent rows. DX12 moves from 7.754 to 0.687 pixels at 1 SPP and from 9.395 to 0.719 at 4 SPP. Vulkan moves from 8.800 to 0.724 and from 9.392 to 0.620. Cycles measures 0.504. RGB error in the same region moves from 0.5735 to 0.3458 and from 0.5149 to 0.2642 on DX12. Vulkan moves from 0.5662 to 0.3479 and from 0.5143 to 0.2627.

The central dark stripe from the fin remains in both grazing cases. Local contrast and some fine contour differences remain. At the 80% crossing on the daylight ball the largest adjacent-row jump in Vulkan 4 SPP increased from 2.116 to 3.048 pixels. The skinned mirror also has two small whole-image error increases listed above. Those results are separate from the original low-contrast staircase.
