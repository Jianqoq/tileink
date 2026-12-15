# Physical lighting

For independent texture coordinates, glTF layers, alpha blending and refraction use [`pbr::Scene`](surface-materials.md). It supports the per-view filters below and native 2×, 4× or 8× coverage via `Scene::msaa`. Tileink Studio uses this path in every mode.

## Ambient occlusion on distant geometry

GTAO and the lower-cost contact approximation compare neighbors in camera-relative coordinates. Both recover eye distance from the RGB24 depth and a reciprocal-depth residual in covered alpha codes. Ambient occlusion requests the residual even with all shadows and ray tracing turned off. A depth uncertainty bound rejects apparent blockers on the receiver plane. This prevents moving bands and speckles on slopes with a large far-to-near ratio. Screen-space occlusion can still miss hidden or off-screen blockers.

## Layered lighting in the Bevy editor

Pass `pbr::Illumination` to `pbr::Scene::render` for an optional prefiltered environment, additional lights and camera paths. Passing `Lighting` directly keeps a single primary light and a conventionally sampled sky.

- **HDR environments.** Decode a linear equirectangular panorama with positive Y up. Run `pbr::EnvironmentMap::integrate` on a worker, upload the result on the rendering device and retire the returned receipt. A 512 × 512 RGBA32F atlas stores the 512 × 256 source, five GGX convolutions, diffuse irradiance divided by π and a 64 × 64 split-sum BRDF table. Integration uses 256 samples. A finite panorama loses small bright features. The split sum approximates anisotropy with a single effective roughness and cannot reproduce directional stretching in the reflected sky.
- **Additional lights.** Up to 16 linear RGB directional, point and spot lights supplement the primary directional source. Point and spot intensities use unit-distance values, inverse-square attenuation and a finite range. Spot cones use inner and outer half-angles in radians about the outgoing axis. When tracing local visibility, stop at the actual light distance. Studio's fill control adds one point and one directional light.
- **Shadows.** Enable `RayEffects::shadows` for hybrid visibility. Set the angular radius of the sun to control penumbra size. With shadow rays disabled there is no fallback shadow pass.
- **Surface precision.** Near a small near plane, inverting raster depth can move an illuminated point behind its own caster. Instead, reconstruct the surface from interpolated clip W and an eye-relative ray through the pixel. This also works with the reflected camera and jittered projections. When tracing secondary rays, the depth target's nonzero alpha codes carry reciprocal-depth residuals. [GPU tests](../../tests/core_materials.rs) compare isolated receivers and genuine contact shadows at different scales.
- **Outdoor lighting.** A cached physical atmosphere supplies the sky, environment lighting and attenuated sunlight from one direction. A panorama can replace the atmosphere. The effects pass integrates height-dependent fog with shadow visibility. Screen-space reflections use a depth crossing followed by interval refinement. Enabling planar ocean reflections adds a mirrored opaque pass clipped against mean sea level. Waves distort the lookup. This approximation cannot reproduce curved-surface visibility.
- **GPU transport.** See [ray queries, denoising and still export](ray-lighting.md) and the [Tidewatch scene](../../examples/tidewatch/README.md).

[Editor tests](../../viewer/tests/lighting.rs) compare HDR and EXR radiance, reopening a document with a relative environment reference, switching lighting settings and adding fill lights. The tests cover SDR output on a shared GPU device.

## Opaque and alpha-tested lighting

Use `Renderer3D::render_lit` for an opaque or alpha-tested surface with a metallic/roughness material. Use `render` for the lower-cost forward path. The two modes share indexed meshes, the camera convention, depth testing and the lifetime rules in [texture exchange](texture-exchange.md). Canvas-only applications allocate neither mode's geometry nor lighting surfaces.

```rust
use tileink::scene3d::*;

let material = Material {
    base_color: [0.96, 0.72, 0.36],
    roughness: 0.2,
    metallic: 1.0,
    ..Material::new(&albedo)
};
let object = LitInstance { motion_id: 1, mesh: &mesh, model: Mat4::IDENTITY, material };
let light = Lighting::new(&sky);
let receipts = renderer.render_lit(&target, [960, 540], View::default(), &[object], light)?;
for receipt in receipts {
    receipt.wait()?;
}
```

Submit texture producers on the same context first. A nonzero extent must match the target. Every accepted pass has its own receipt. A zero dimension pauses rendering. Material-count changes rebuild read edges while retaining the HDR surface, lighting pipeline and temporary attachments at fixed size.

Use `Material::metallic_roughness` for a linear data texture with roughness in G, metallic in B and the same alpha coverage as the base map. Supply `AddressMode::Clamp`, `Repeat` or `Mirror` independently for U and V. `Renderer3D::set_debug_view` exposes albedo, normals, roughness, metallic or device depth without exposure or tone mapping.

## Antialiasing per viewport

Each viewport has its own reconstruction state. Call `Renderer3D::set_super_resolution` to select FSR Native AA, DLAA, an upscale preset or Off. DLSS Ray Reconstruction handles any requested DLSS upscale in the same evaluation. Render the UI after reconstruction. See [provider setup and motion limits](ray-lighting.md).

- `pbr::Instance::motion_id` identifies the same primitive across draw reordering. For filtered camera paths, set the corresponding `trace::Instance::with_motion_id` on moving rigid primitives. Call `reset_history` on a camera cut.
- `render_msaa` and `pbr::Scene::msaa` accept `Msaa::{Off, X2, X4, X8}`. Check `context.supports_msaa(Msaa::X8)` before offering a count. The available set must support both color formats and depth. An unsupported request returns an error. Multisampling resolves before UI composition. Transparent peeling keeps a single depth per pixel. The packed deferred path uses post filters only.

The [original benchmark](aa-comparison.md) reports measurements on an older filter set. See [the current comparison](audits/runtime-rendering.md) for FSR, DLSS and camera path reconstruction.

Ordinary `render` stays single-sample. The [interactive viewer](../../viewer/README.md) shows how to change modes and how to schedule convergence on a stationary window.

## Material and lighting conventions

- Supply a premultiplied sRGB RGBA8 albedo. The shader divides by alpha, multiplies straight sRGB by `base_color`, then decodes sRGB before lighting. Zero alpha is discarded. The same `alpha_cutoff` applies in all camera passes and the light pass. Covered pixels are opaque. Sorted translucent surfaces are outside this path.
- Components of base color, roughness, metallic and alpha cutoff are in [0, 1]. The implementation uses GGX with Smith masking, Schlick Fresnel, a dielectric normal-incidence reflectance of 0.04 and an effective roughness floor of 0.045. Roughness and metallic each have eight bits. The octahedral normal uses two eight-bit channels.
- The environment is an opaque equirectangular sRGB image. Positive Y points to the top, positive X to the center and positive Z to three quarters of the width. Decoded radiance is scaled by `environment_scale`. A deterministic Hammersley sequence samples diffuse and specular lobes independently. Set `samples` from 1 to 64. Low counts can show structured noise with bright, small light sources.
- `View::light` points toward the directional light. `irradiance` is linear RGB. Use the layered scene with ray queries for shadow visibility.
- Lighting accumulates in linear RGBA16F. Exposure multiplies scene radiance before an ACES filmic fit and sRGB encoding. The result is premultiplied RGBA8 for Canvas or presentation. This supports HDR scene lighting and SDR output. It does not configure an HDR swap chain.

## Pipeline and regression scene

The lit route uses separate hardware raster passes for base color, material and packed 24-bit camera depth. This reuses the existing single-color attachment path at the cost of repeated geometry processing. The material attachment must replace all four channels, because its alpha channel stores metallic. Applying source-over there blended hidden material into the front surface. A reversed-order regression verifies that a foreground dielectric hides a metal regardless of submission order.

Run `cargo run --release --example material_studio`. The scene uses five spheres, a continuous floor sweep and rectangular light sources in an environment painted by Canvas. The example saves three images under `target/`.

| Image | What to inspect |
| --- | --- |
| `material-studio.png` | The polished metal spheres reflect the studio lights. The white and red rough surfaces have broader highlights. |
| `material-direct.png` | Turning off environment illumination removes the reflected light panels and darkens the shadows. |
| `material-highlights.png` | Quarter exposure reveals highlight detail without changing coverage. |

The example checks SDR output on DX12 and Vulkan. Metal still needs a hardware check.

Run `cargo test --release --test physical_lighting --test core_materials -- --test-threads=1` for lighting, reconstruction, camera motion and layer coverage.
