# Layered surface materials

[中文对照表与改进方向](surface-materials.zh-CN.md)

The [viewer](../../viewer/README.md) uses `scene3d::pbr::Scene`. The earlier deferred material stored only base color, normal, roughness and metallic. That layout cannot describe independent texture coordinates, layered highlights or partially transparent surfaces. The forward surface shader evaluates all layers at the fragment, with a separate pass for the opaque input when transmission is visible.

## Data and lifetime

Upload geometry with `Mesh::with_attributes`, and provide one `pbr::Attributes` per vertex. Upload straight RGBA8 images with `pbr::Atlas::upload` and retain the returned receipt through completion. Texture slots reference image indices. One image can serve several slots with different sampling or color interpretation. A single atlas currently holds up to 16,384 × 16,384 texels, subject to device limits. There are up to 16,383 material rows.

Build a `pbr::Scene` from the atlas, material slice and visible instance candidates. Each candidate supplies a LOD chain, transform, material index and stable `motion_id`. The renderer selects detail from camera and shadow bounds. One `Renderer3D` per view owns reusable attachments, debug selection and temporal history. `Scene::msaa` selects hardware coverage. The viewer selects one [AA mode](physical-lighting.md#antialiasing-per-viewport) at a time. Reset temporal history after discontinuous edits, including variant changes.

The DX12 and Vulkan pipelines compile [HLSL](../../src/shaders/surface.hlsl). The [Metal entry points](../../src/shaders/surface.metal) share [the shading code](../../src/shaders/surface.hlsli) and [BRDF functions](../../src/shaders/surface_brdf.hlsli). Metal still requires verification on Apple hardware.

## What the file specifies

The [glTF 2.0 material model](https://registry.khronos.org/glTF/specs/2.0/glTF-2.0.html#materials) defines how the texture channels and factors combine. The [Khronos extension registry](https://github.com/KhronosGroup/glTF/blob/main/extensions/README.md) distinguishes stable specifications, work in progress and archived workflows. Applications select numerical approximations for real-time shading and integration. Images depend on the lighting, exposure, sampling and display transform too.

Base and emissive RGB use sRGB decoding per texel. Factors, vertex colors and data maps are linear. The viewer uses `COLOR_0` by default. **Material → Vertex colors** selects a different set for the model. Primitives lacking the selection retain their default color. The metallic/roughness map uses B and G. Single-sided surfaces discard back faces and the double-sided path reverses their normals. Negative transform determinants reverse winding.

The importer handles four UV sets, independent `KHR_texture_transform` offsets, rotations, scales and overrides, and clamp, repeat and mirror addressing per axis. The [atlas](../../src/native/scene3d/pbr/atlas.rs) shares the base level and downsamples separate color and data chains, area-weighting edge texels on odd dimensions. Both chains and the energy table count against atlas capacity. Transformed UV gradients drive all six glTF minification modes. The default trilinear filter takes up to eight samples along the major axis at oblique angles. Explicit non-mipmapped filters can still shimmer. The viewer accepts JPEG and PNG. Basis Universal remains unsupported.

With authored normals, the viewer uses supplied tangents when available. For missing frames needed by a normal, coat normal or anisotropy map, [MikkTSpace](../../viewer/src/asset/tangents.rs) generates per-corner tangents and splits discontinuities, including mirrored UV seams. Degenerate frames fall back to an orthogonal direction. A primitive shares one tangent frame across maps and variants. Bakes using different UV frames can disagree. Direct renderer clients that omit tangents still have a derivative fallback.

The occlusion texture contributes `1 + strength × (R − 1)`. A positive `Scene::contact_radius` in world units adds dynamic contact occlusion. The shader uses the current opaque depth to find the horizon over eight directions, sampling three distances per direction up to 96 pixels. Both terms affect only environment lighting. Hidden and off-screen surfaces cannot contribute. Set the radius to zero to disable the dynamic term.

OPAQUE ignores alpha. MASK compares the combined base alpha against the cutoff in camera and shadow passes. In lit output, BLEND uses [per-pixel depth peeling](../../src/native/scene3d/pbr/transparency.rs) in front of the opaque depth. Intersections can reverse order across a triangle. Each layer contributes linear premultiplied RGBA16F to the front-to-back composite before display conversion. All-unlit output skips the filmic curve. `Scene::max_transparent_layers` accepts 1–255. The viewer keeps the nearest eight layers and drops deeper contributions. More layers require more passes. Surfaces tied at 24-bit depth cannot be separated. MSAA covers edges but keeps one peeling depth per pixel. There are no colored transparent shadows. The viewer uses a studio environment and directional source, independent of embedded scene lights.

## Algorithms

Each row below names a `KHR_materials_` extension. The first thirteen are listed as ratified in the [registry](https://github.com/KhronosGroup/glTF/blob/main/extensions/README.md#ratified-khronos-extensions).

| Extension | Viewer implementation |
| --- | --- |
| `unlit` | Base texture, tint, vertex color and coverage without lighting. A mixed lit and unlit HDR composite shares the final display transform. |
| `emissive_strength` | Linear emission multiplied by the strength before filmic tone mapping. It does not illuminate neighboring geometry. |
| `ior` | Dielectric reflectance from the interface index and Snell refraction. |
| `specular` | Strength in A and specular color in sRGB. Scales the dielectric lobe with energy removed from diffuse. |
| `clearcoat` | Separate GGX layer with its own normal, R weight, G roughness and Fresnel attenuation of the layers below. |
| `sheen` | Charlie distribution with Neubelt visibility. Approximate environment and energy compensation at grazing angles. |
| `anisotropy` | Independent GGX tangent and bitangent widths. Rotate the RG direction and modulate strength by B. |
| `iridescence` | Thin-film interference with polarized interface terms at three RGB wavelengths. R controls strength and G interpolates thickness in nanometers. This approximates spectral integration. |
| `retroreflection` | Blend the base response against the microfacet response with reflected view direction. Coat and sheen remain separate. |
| `transmission` | R-weighted refraction of an opaque radiance pass. A small roughness footprint approximates blur. Missing screen samples fall back to the environment. |
| `volume` | G-weighted thickness, model scale and Beer–Lambert attenuation using the authored distance and color. |
| `dispersion` | Separate red, green and blue transmission directions from the IOR spread. |
| `variants` | Model-wide named selection. Per-primitive mappings override the default material and leave unmapped primitives unchanged. |

The base metallic/roughness lobe uses GGX with correlated Smith masking and Schlick Fresnel. Its width is `α = r²` down to the mirror limit. Direct highlights use the pixel footprint of the half-vector relative to the normal to filter sharp peaks. A [64 × 64 lookup table](../../src/native/scene3d/pbr/energy.rs) integrates unit-Fresnel directional albedo with 2,048 samples per entry and stores its cosine-weighted average. Direct and environment lighting use these values and average Schlick reflectance to approximate multiple scattering. Anisotropic lookup uses the mean of the two widths.

The built-in studio sky uses a deterministic Hammersley sequence for diffuse and specular integration. Imported HDR and EXR panoramas use [prefiltered lighting](physical-lighting.md#layered-lighting-in-the-bevy-editor) with a split-sum BRDF approximation. Isotropic lobes orient the samples from the world normal so an unused UV tangent cannot rotate the finite sample set. Anisotropic lobes still use the tangent frame. Refraction reads logarithmically encoded opaque radiance. Depth peeling orders alpha coverage. It does not trace light through multiple glass interfaces. A single screen lookup cannot recover occluded geometry, off-screen objects or caustics. The thickness map estimates the path through the medium.

| Other specification | Support and limits |
| --- | --- |
| [Diffuse transmission](https://github.com/KhronosGroup/glTF/tree/main/extensions/2.0/Khronos/KHR_materials_diffuse_transmission) | Release candidate. Back lighting, A weight, sRGB tint and volume attenuation. |
| [Subsurface proposal](https://github.com/KhronosGroup/glTF/pull/1928) | Draft. `scatterDistance` and `scatterColor` drive an approximate local scattering term. No spatial diffusion or multiple scattering. |
| [Specular/glossiness](https://github.com/KhronosGroup/glTF/tree/main/extensions/2.0/Archived/KHR_materials_pbrSpecularGlossiness) | Archived workflow. Diffuse and specular RGB inputs, glossiness in A and roughness derived from the product of glossiness inputs. |

## Checks

Run `cargo test --release --test core_materials --test surface_materials -- --test-threads=1` to check metal energy in a white furnace, oblique texture filtering, moving occluders, intersecting transparent faces and material channels. The importer tests in `viewer/tests/assets.rs` exercise required extensions, variants, transformed maps, vertex colors, samplers and invalid references. For visual inspection use the [Khronos sample assets](https://github.com/KhronosGroup/glTF-Sample-Assets/tree/main/Models). The Windows checks used WaterBottle, MaterialsVariantsShoe, DispersionTest, IridescenceSuzanne, AnisotropyDiscTest and EmissiveStrengthTest. These smoke tests check rendering and interaction. They do not establish pixel parity with a reference path tracer.
