# Point-sampled atlas programs

A host that owns a block atlas can extend the path tracer with material data, an environment and medium boundaries. Attach a program to the atlas before building the scene. Its source is **trusted application code** compiled with the renderer. Never accept shader strings from a resource pack, network peer or interchange file. The renderer has no dependency on a game, asset format or optional reconstruction SDK.

## Host contract

```rust
use tileink::scene3d::pbr::PointPathShader;

let program = atlas.set_point_path_program(
    PointPathShader { path: include_str!("surface.hlsli"), emission: None },
    None,
)?;
let mut frame = [[0.0_f32; 4]; 8];
frame[0] = [1.0, 1.0, 1.0, 0.0];
program.set_parameters(frame)?;
program.set_table(&[])?;
```

* Use one full-page, clamped level-zero color atlas with untransformed point-sampled UV0 shared by all material rows. A textured emitter uses the same map and coordinates. Keep other maps in the optional lookup. Closed thickness media are rejected. Open interfaces can change the program's region.
* For emission derived from the base atlas alone, call `atlas.set_point_path_base_program(shader)`. Both shader hooks can read `path_maps[0]`, including its alpha channel. No second texture is bound. With `set_point_path_program`, an emission source still requires a separate single-layer non-array `Rgba8Unorm` lookup on the same device. It is bound to `path_maps[1]`.
* Changing shader code, page identity or emission distribution requires preparing the scene again. Treat compiled source and lookup contents as immutable during rendering. The handle shares the lifetime of the attached program.
* Each launch snapshots eight finite `float4` rows and an optional table of `uint4`s of at most 4 MiB. Update before recording the frame. Do not change data halfway through one progressive accumulation. Empty tables are supported. The host owns validation of the table format, indices and image extents. No table or extra page is required on the ordinary rendering path.
* This extension targets sampled ray transport. It does not change raster shading, mesh opacity, alpha cutouts, visibility masks or acceleration structure contents. Do not enable lobes absent from the material layout by mutating packed fields.

## Shader contract

An optional hook can composite transient effects on reflected segments. Define `TI_POINT_REFLECTION` as a scalar enable expression and implement the function below in the same source. Omitting the macro removes the code. The ray origin and direction are those of the current reflected segment, in renderer coordinates. Use the open interval before the nearest surface. A miss passes the maximum finite float. Only add throughput-weighted radiance and adjust throughput. The callback never replaces scene geometry or shadow visibility. It runs after mirror or glossy reflection and can continue through glass. A diffuse or fully spread scattering event ends that chain. Keep the original effect in the host's primary image.

```hlsl
#define TI_POINT_REFLECTION (TI_POINT_COUNT > 0u)
void ti_program_reflection(uint region, float3 origin, float3 direction, float maxDistance,
    inout float3 beta, inout float3 light) {}
```

Supply all five functions in the path source. This example is neutral for the initial parameters above.

```hlsl
uint ti_program_camera() { return 0u; }
uint ti_program_cross(uint region, uint row, bool front) { return region; }
void ti_program_segment(uint region, bool primary, float3 origin, float3 direction,
    float distance, uint2 pixel, uint index, inout float3 beta, inout float3 light) {}
float3 ti_program_sky(float3 direction, float3 base) { return base; }
void ti_program_surface(float3 position, float2 uv, float4 tangent, uint row, inout float4 m[16]) {
    m[0].rgb *= TI_POINT_PARAM(0u).rgb;
}
```

- `TI_POINT_PARAM(i)` reads parameter rows 0 to 7. `TI_POINT_COUNT` counts table rows. `TI_POINT_ROW(i)` and `TI_POINT_WORD(i)` address whole rows and scalar words respectively. Check bounds before reading. `path_maps[0]` holds the shared color page. Use `#if TI_POINT_LOOKUP` for `path_maps[1]`. Use integer `Load` for raw channels.
- Camera and crossing hooks return a region ID from 0 to 255. Only transmission events cross an interface. A reflected path remains in its current medium. Use `region`, `direction` and `distance` for secondary extinction. Only the primary segment guarantees the exact origin. A miss passes the maximum finite float distance. Bound that input before computing positions. Add in-scattered light weighted by the incoming throughput, then attenuate `beta`. Camera sky evaluations may use zero pixel and index.
- The environment hook must be deterministic for a direction. Direct environment draws and BSDF misses share it. It does not change the sampling PDF. Keep display-only celestial disks out of the direct contribution if a separate directional light supplies their energy.
- The surface hook runs after UV and material evaluation and before transport and reconstruction guides. The world tangent has handedness in `w`. Key evaluated fields are linear base color in `m[0].rgb`, metalness and perceptual roughness in `m[1].xy`, emission color and scale in `m[2]`, IOR in `m[3].z`, transmission in `m[8].z`, and the normalized shading normal in `m[12].xyz`. Keep geometric orientation and material identity in `m[14]` unchanged. Specializations can eliminate unused fields.
- If the surface hook always keeps zero transmission at zero, it can define `TI_POINT_PRESERVE_TRANSMISSION_SUPPORT` to `1`. Hybrid thin-sheet shadow rays can then use the palette to skip full shading on rows with zero transmission. Alpha coverage is still evaluated, and a row with positive transmission still runs the surface hook.

For a modulation of a textured emitter, provide this additional function in `PointPathShader::emission` and apply the same factor in the surface hook. The shared code runs during light preparation as well as lighting. Keep it independent of per-frame data and path state.

```hlsl
float3 ti_program_emission(uint row, uint2 texel, uint width, float2 pixel, float3 base) {
    return base;
}
```

Register potentially luminous rows in the material table so light selection includes them. The emission callback only modifies the contribution of those texels. A shader that changes the hit appearance alone cannot add new lights to the distribution.

See [point-path integration tests](../../tests/sampling_query/point_path.rs) for native examples and [terrain measurements](experiments/lumenfold-optics.md) for a client implementation.
