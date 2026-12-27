# Blender material compatibility

This audit covers the Tileink Blender extension. Follow [SceneCache.material and surface_options](tileink/scene.py), the [worker surface conversion](../../examples/reference_trace/assets.rs) and [instance material options](../../examples/reference_trace/blender.rs). The [native material](../../src/native/scene3d/pbr/material.rs) exposes more parameters and texture slots than the extension exports.

## What survives export

| Blender input | Data sent to Tileink | Limit |
|---|---|---|
| Active Material Output → Surface | Direct Principled BSDF, Glass BSDF or Emission | A constant Mix Shader between two plain Principled or Glass nodes approximates the mixture with one weighted surface. Textured and spatial mixtures need a provider. Unsupported roots fall back to viewport properties. |
| Base Color | Constant RGB or directly linked Image Texture | The worker binds one base map, UV 0, repeat, linear filtering and identity transform. The exporter reads the active UV layer. It ignores the image node's mapping, vector source, extension and filter settings. The base image is quantized to RGBA8. |
| Metallic, Roughness, Specular IOR Level, IOR | Socket defaults and a directly linked roughness image. IOR is at least 1. | Metallic, IOR and specular textures are unsupported. |
| Normal | Tangent-space Normal Map driven by an image, with constant strength | Bump, object-space normals and procedural chains are unsupported. |
| Transmission Weight | Continuous weight or direct image, including the alpha output. Glass BSDF has unit transmission. | A thin wall uses zero thickness. Use closed geometry for a participating volume. |
| Alpha | Constant alpha, or the alpha output of the same base image, enables blending. One Math Round between those sockets selects a 0.5 cutoff. | Separate masks and other threshold networks are ignored. |
| Thin Wall and Subsurface Weight | Thin diffuse transmission when the unlinked Thin Wall setting is enabled and a constant weight can be resolved | A narrow evaluator accepts defaults, Value, numeric Object attributes and limited subtraction. No general subsurface scattering or field evaluation. |
| Principled Emission Color or Emission shader Color | Constant color or a direct Image Texture Color output, multiplied by scalar strength. Texture colors use the sRGB atlas and decode to linear RGB before multiplication. | Flat projection, repeat, implicit UVs and LDR RGB. Textured emitters participate in direct-light sampling and use interpolated UVs on ray hits. |
| Coat and sheen | Coat weight and roughness, sheen weight times tint and its roughness | No textured coat or sheen inputs, separate coat normals, coat IOR or coat tint. Specular tint, thin film and anisotropy are also missing. |
| Material Output → Volume and Displacement | Homogeneous Volume Absorption on a surface uses extinction per channel of `density * max(0, 1 - color)`. | Unsupported volume-only enclosures are omitted with a warning. No scattering volume or shader displacement. Evaluated mesh modifiers can change the geometry. |
| Procedural inputs and simulation data | No general node graph traversal | Noise, Voronoi, Color Ramp, vertex color, foam and flow attributes need explicit translation or a compatible baked representation. |

## Static player snapshots

For local `export_player.py --render-graph` conversions, [static material handling](tileink/static_materials.py) can recover base colors which the live bridge cannot evaluate. This also applies when the Demo opens a local `.blend`. Existing exported bundles keep their original data. Re-export to a new directory to recover missing maps. Use `--no-static-materials` for the previous conversion. The explicit RTXPT import paths keep their source materials.

- For an unmodified, single-user mesh with a single Principled material and no UVs, the exporter can verify a rectangular row-major quad grid. It creates temporary UVs on a copy. Cycles evaluates an eligible static color field in isolation on the CPU, with four samples per output texel and a linear box filter. Each dimension is based on the vertex count along that axis plus four border texels, capped at 4096 or the requested smaller texture limit. The cap applies to generated maps. The real renderer lights the surface. No camera image, light or shadow is baked. The temporary scene, materials and geometry are removed on exit.
- When an unsupported tint or multiplication chain has a single identifiable sRGB color image on standard UVs, the player can retain that image and report the unsupported tint. This approximates spatial weathering. Masks, multiple maps, rotated coordinates and arbitrary mixtures do not qualify. Normal, roughness and transmission conversion retain their original rules.
- Extra textures increase import time, storage and potentially VRAM. The live extension, GPU pose providers, mixed water closures and volumes do not gain general node evaluation. Test the static path with `blender --background --factory-startup --disable-autoexec --python-exit-code 1 --python scripts/blender/test_player_import.py`.

## Export spot checks

The [fluid integration test](../../plugins/fluid/tests/blender.py) checks constant transmission, alpha, extinction, Glass IOR, the weighted approximation, data texture bytes, and GPU material output. It does not measure parity with Cycles.

An oriented, open refractive interface has one optical transition at each hit. In a provider's material factors set `open_interface=True`, use positive thickness for refraction and orient faces toward the exterior. This excludes the sheet from containment tests and the medium stack. It cannot model nested interiors, distance absorption or scattering across the sheet. Closed solids retain their usual medium tracking. The [fluid extension](../../plugins/fluid/README.md) updates its surface and materials together through the [GPU pose interface](tileink/poses.py).
