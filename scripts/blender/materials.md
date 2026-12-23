# Blender material compatibility

This audit covers the Tileink Blender extension. Follow [SceneCache.material and surface_options](tileink/scene.py), the [worker surface conversion](../../examples/reference_trace/render.rs) and [instance material options](../../examples/reference_trace/blender.rs). The [native material](../../src/native/scene3d/pbr/material.rs) exposes more parameters and texture slots than the extension exports.

## What survives export

| Blender input | Data sent to Tileink | Limit |
|---|---|---|
| Active Material Output → Surface | Direct Principled BSDF or Emission | Glass BSDF, Diffuse BSDF, Mix Shader, Add Shader and node groups at the root fall back to the material's viewport properties. |
| Base Color | Constant RGB or directly linked Image Texture | The worker binds one base map, UV 0, repeat, linear filtering and identity transform. The exporter reads the active UV layer. It ignores the image node's mapping, vector source, extension and filter settings. The base image is quantized to RGBA8. |
| Metallic, Roughness, Specular IOR Level, IOR | Socket defaults, with IOR clamped to at least 1 | Texture and procedural connections do not drive these values. Normal Map and Bump are also unsupported. |
| Transmission Weight | Any positive default sets glass and the worker uses transmission and thickness of 1 | Intermediate weights are lost. Glass does not carry a volume absorption node. |
| Alpha | Alpha output of the same base image enables blending. One Math Round between those sockets selects a 0.5 cutoff. | Constant alpha, separate masks and other threshold networks are ignored. |
| Thin Wall and Subsurface Weight | Thin diffuse transmission when the unlinked Thin Wall setting is enabled and a constant weight can be resolved | A narrow evaluator accepts defaults, Value, numeric Object attributes and limited subtraction. No general subsurface scattering or field evaluation. |
| Coat, sheen and emission | Coat weight and roughness, sheen weight times tint and its roughness, emission color times strength | No textured inputs, separate coat normals, coat IOR or coat tint. Specular tint, thin film and anisotropy are also missing. |
| Material Output → Volume and Displacement | No shader data | No volume absorption, scattering or shader displacement. A modifier that changes the evaluated mesh can still change the geometry. |
| Procedural inputs and simulation data | No general node graph traversal | Noise, Voronoi, Color Ramp, vertex color, foam and flow attributes need explicit translation or a compatible baked representation. |

## Export spot checks

Checked with Blender 5.3.1 in a factory scene. These checks inspect the exported material and warnings. They do not measure image parity with Cycles.

* Setting Principled transmission to 0, 0.01, 0.5 and 1 produced glass flags false, true, true and true. Setting unlinked Alpha to 0.35 produced no alpha option or warning.
* Connecting a single image to Base Color, Alpha, Metallic and Roughness and connecting Bump to Normal produced a base texture, alpha blending and three unsupported-link warnings. Volume Absorption and Displacement on the same material produced no additional warnings.
* Connecting Glass BSDF, Diffuse BSDF or Mix Shader to Surface produced a fallback warning. Standalone constant Emission exported radiance.

For water, check continuous transmission, roughness, normals, absorption and foam separately. The [GPU pose interface](tileink/poses.py) can deform a fixed mesh. It does not automatically transfer a solver's fields into the material or provide stable vertex correspondence for a remeshed splash.
