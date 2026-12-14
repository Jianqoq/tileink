# Physical lighting

For independent texture coordinates, glTF layers, alpha blending and refraction use [`pbr::Scene`](surface-materials.md). It supports the per-view filters below and native 2×, 4× or 8× coverage via `Scene::msaa`. Tileink Studio uses this path in every mode.

## Ambient occlusion on distant geometry

GTAO and the lower-cost contact approximation compare neighbors in camera-relative coordinates. Both recover eye distance from the RGB24 depth and a reciprocal-depth residual in covered alpha codes. Ambient occlusion requests the residual even with all shadows and ray tracing turned off. A depth uncertainty bound rejects apparent blockers on the receiver plane. This prevents moving bands and speckles on slopes with a large far-to-near ratio. Screen-space occlusion can still miss hidden or off-screen blockers.

## Layered lighting in the Bevy editor

Pass `pbr::Illumination` to `pbr::Scene::render` for an optional prefiltered environment, additional lights and four directional shadow cascades. Passing `Lighting` directly keeps a single primary light and a conventionally sampled sky.

- **HDR environments.** Decode a linear equirectangular panorama with positive Y up. Run `pbr::EnvironmentMap::integrate` on a worker, upload the result on the rendering device and retire the returned receipt. A 512 × 512 RGBA32F atlas stores the 512 × 256 source, five GGX convolutions, diffuse irradiance divided by π and a 64 × 64 split-sum BRDF table. Integration uses 256 samples. A finite panorama loses small bright features. The split sum approximates anisotropy with a single effective roughness and cannot reproduce directional stretching in the reflected sky.
- **Additional lights.** Up to 16 linear RGB directional, point and spot lights supplement the primary directional source. Point and spot intensities use unit-distance values, inverse-square attenuation and a finite range. Spot cones use inner and outer half-angles in radians about the outgoing axis. Enable local shadows for point and spot sources. Each uses up to six faces in the shared atlas. Additional directional lights remain unshadowed. Studio's fill control adds one point and one directional light.
- **Shadows.** Enable `primary.shadow` and `cascades` to fit four overlapping frustum intervals into stabilized orthographic tiles. `ShadowSettings` controls the requested tile edge, atlas budget, crossfade, solar angular radius, contact length and split overlay. A zero angular radius selects quadratic PCF. Positive angles enable a blocker search and a variable PCSS penumbra. Per-split receiver bias scales with the actual world-space texel. Large light counts can reduce the effective resolution. Short contact rays only see opaque camera depth.
- **Surface precision.** Near a small near plane, inverting raster depth can move an illuminated point behind its own caster. Instead, reconstruct the surface from interpolated clip W and an eye-relative ray through the pixel. This also works with the reflected camera and jittered projections. When tracing secondary rays, the depth target's nonzero alpha codes carry reciprocal-depth residuals. [GPU tests](../../tests/core_materials.rs) compare isolated receivers and genuine contact shadows at different scales.
- **Outdoor lighting.** A cached physical atmosphere supplies the sky, environment lighting and attenuated sunlight from one direction. A panorama can replace the atmosphere. The effects pass integrates height-dependent fog with shadow visibility. Screen-space reflections use a depth crossing followed by interval refinement. Enabling planar ocean reflections adds a mirrored opaque pass clipped against mean sea level. Waves distort the lookup. This approximation cannot reproduce curved-surface visibility.
- **GPU transport.** See [ray queries, probes and offline rendering](ray-lighting.md) and the [Tidewatch scene](../../examples/tidewatch/README.md).

[Editor tests](../../viewer/tests/lighting.rs) compare HDR and EXR radiance, reopening a document with a relative environment reference, enabling cascades and adding fill lights. The tests cover SDR output on a shared GPU device.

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
let mut light = Lighting::new(&sky);
light.shadow = Some(ShadowMap { center: Vec3::ZERO, radius: 4.0, bias: 0.0005 });
let receipts = renderer.render_lit(&target, [960, 540], View::default(), &[object], light)?;
for receipt in receipts {
    receipt.wait()?;
}
```

Submit texture producers on the same context first. A nonzero extent must match the target. Every accepted pass has its own receipt. A zero dimension pauses rendering. Material-count changes rebuild read edges while retaining the HDR surface, lighting pipeline and temporary attachments at fixed size and shadow topology.

Use `Material::metallic_roughness` for a linear data texture with roughness in G, metallic in B and the same alpha coverage as the base map. Supply `AddressMode::Clamp`, `Repeat` or `Mirror` independently for U and V. `Renderer3D::set_debug_view` exposes albedo, normals, roughness, metallic or device depth without exposure or tone mapping.

## Antialiasing per viewport

Each `Renderer3D` owns its own reconstruction settings and temporal buffers. The default is `AntiAliasing::Off`. Call `set_anti_aliasing` before `render_lit` or `Scene3D::render`. Composite the resulting texture into a Canvas after reconstruction so UI text and control edges remain independent.

- `Fxaa` filters along a local luminance and coverage gradient in display space.
- `Smaa` runs [SMAA 1x High](https://www.iryoku.com/smaa/) as three compute passes. Color and alpha edge detection use local contrast adaptation. Weight calculation prioritizes diagonal edges, checks corners and uses the [reference tables](https://github.com/iryoku/smaa/tree/master/Textures) with 16 orthogonal and 8 diagonal search steps. The last pass blends premultiplied neighbors. The [license](../../src/shaders/smaa/LICENSE.txt) covers the tables and adapted algorithm.
- `Taa` uses a 16-phase stratified jitter pattern. Assign each `LitInstance` or `pbr::Instance` a unique, persistent `motion_id`. `Scene3D` uses its existing keys. The renderer matches IDs across culling and reorder, then derives per-pixel velocity from current depth and both camera and object transforms. History updates only after accepted submission. Dissimilar IDs and incompatible depths reject history. A 3 × 3 variance bound and velocity-dependent response suppress trails. Rigid motion includes rotation and scale. For GPU-deformed meshes, supply the current stream and the previous stream for that view to track per-vertex motion. Blended pixels use current color because the layers can move independently. Call `reset_history()` on cuts, asset replacement and discontinuous material or lighting changes. A resize, mode or debug change also invalidates history.
- `render_msaa` and `pbr::Scene::msaa` accept `Msaa::{Off, X2, X4, X8}`. Check `context.supports_msaa(Msaa::X8)` before offering a count. The available set must support both color formats and depth. An unsupported request returns an error. Multisampling resolves before UI composition. Transparent peeling keeps a single depth per pixel. The packed deferred path uses post filters only.

[AA benchmark and measurements](aa-comparison.md) cover two Studio models, static quality, motion, GPU intervals and memory.

Ordinary `render` stays single-sample. The [interactive viewer](../../viewer/README.md) shows how to change modes and how to schedule convergence on a stationary window.

## Material and lighting conventions

- Supply a premultiplied sRGB RGBA8 albedo. The shader divides by alpha, multiplies straight sRGB by `base_color`, then decodes sRGB before lighting. Zero alpha is discarded. The same `alpha_cutoff` applies in all camera passes and the light pass. Covered pixels are opaque. Sorted translucent surfaces are outside this path.
- Components of base color, roughness, metallic and alpha cutoff are in [0, 1]. The implementation uses GGX with Smith masking, Schlick Fresnel, a dielectric normal-incidence reflectance of 0.04 and an effective roughness floor of 0.045. Roughness and metallic each have eight bits. The octahedral normal uses two eight-bit channels.
- The environment is an opaque equirectangular sRGB image. Positive Y points to the top, positive X to the center and positive Z to three quarters of the width. Decoded radiance is scaled by `environment_scale`. A deterministic Hammersley sequence samples diffuse and specular lobes independently. Set `samples` from 1 to 64. Low counts can show structured noise with bright, small light sources.
- `View::light` points toward the directional light. `irradiance` is linear RGB. The optional orthographic shadow volume spans twice the radius along each light-space axis. A texel-snapped projection and nine depth comparisons filter the shadow. Increase the radius to include off-camera casters. Points outside the volume are lit.
- Lighting accumulates in linear RGBA16F. Exposure multiplies scene radiance before an ACES filmic fit and sRGB encoding. The result is premultiplied RGBA8 for Canvas or presentation. This supports HDR scene lighting and SDR output. It does not configure an HDR swap chain.

## Pipeline and regression scene

The lit route uses separate hardware raster passes for base color, material and packed 24-bit camera depth. Shadows add a fourth raster pass. This reuses the existing single-color attachment path at the cost of repeated geometry processing. The material attachment must replace all four channels, because its alpha channel stores metallic. Applying source-over there blended hidden material into the front surface. A reversed-order regression verifies that a foreground dielectric hides a metal regardless of submission order.

Run `cargo run --release --example material_studio`. The scene uses five spheres, a continuous floor sweep and rectangular light sources in an environment painted by Canvas. The example saves four images under `target/`.

| Image | What to inspect |
| --- | --- |
| `material-studio.png` | The polished metal spheres reflect the studio lights. The white and red rough surfaces have broader highlights. |
| `material-direct.png` | Turning off environment illumination removes the reflected light panels and darkens the shadows. |
| `material-unshadowed.png` | Turning off the shadow pass leaves the floor lit under the objects. |
| `material-highlights.png` | Quarter exposure reveals highlight detail without changing coverage. |

![Material studio reference on DX12](reference/material-studio.png)

On an RTX 4090 (Windows 11, driver 32.0.16.1088), DX12 and Vulkan differed by at most one channel unit per pixel in each of these four 1152 × 672 images. The numbers of differing pixels in table order were 18, 2, 16 and 8. The DX12 reference above is a visual comparison for this scene, not a bit-exact cross-device oracle. The Metal shaders still need an Apple runtime check.

Run `cargo test --release --test physical_lighting --test viewport -- --test-threads=1` for exposure, materials, shadow receivers, transparent casters, depth order, invalid inputs, suspension and resize coverage.
