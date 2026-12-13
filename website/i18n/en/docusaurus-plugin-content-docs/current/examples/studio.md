---
title: Interactive 3D viewer
---

# Tileink Studio

Place the `gfx_ui_shadcn` checkout beside Tileink. From the repository root, run the desktop example. Windows defaults to DX12. Select one backend per build.

```powershell
cargo run --release --manifest-path viewer/Cargo.toml
cargo run --release --manifest-path viewer/Cargo.toml -- "C:\models\scene.glb"
cargo run --release --manifest-path viewer/Cargo.toml --no-default-features --features vulkan
```

Use **Open** for static glTF, GLB, OBJ with MTL, or STL files. Drag to orbit and scroll to zoom. Select **Pan** to translate the camera. Use the scene tree to select or hide nodes. **Focus** fits the selected subtree. **Material** edits a shared material and **Transform** edits the local transform.

## Antialiasing for each view

Use a separate `Renderer3D` per view. Both can share a `NativeContext`. Select the filter before `render_lit` or `Scene3D::render`. Composite the filtered result with `Canvas::push_viewport`. Text and controls render separately.

```rust
let mut left = Renderer3D::new(&context);
let mut right = Renderer3D::new(&context);
left.set_anti_aliasing(AntiAliasing::Fxaa);
right.set_anti_aliasing(AntiAliasing::Off);
```

In **Render**, click **AA** to cycle FXAA, SMAA 1x High, supported MSAA counts (2×, 4×, 8×), TAA and Off. The viewer defaults to FXAA. The library defaults to Off. SMAA uses orthogonal and diagonal searches, lookup tables and corner handling. Query `context.supports_msaa(Msaa::X4)` before setting `pbr::Scene::msaa`.

TAA tracks camera and rigid object motion with stable `motion_id` values. Depth and object checks reject disocclusions. Neighborhood bounds limit trails. Keep history during ordinary transforms and call `reset_history()` after cuts, asset replacements or abrupt material and lighting changes. Blended pixels use current color. Per-vertex deformation history remains unsupported. See [quality and performance measurements](https://github.com/Jianqoq/tileink/blob/main/docs/native/aa-comparison.md).

## Materials and variants

The importer supports base color, metallic and roughness, normal, occlusion and emissive maps with independent UVs and transforms. It handles opaque, masked and blended surfaces. Click **Variant** in **Material** to cycle named assignments when available.

Use **Material → Vertex colors** to switch between sets when available. The default is `COLOR_0`. The importer generates missing tangents with MikkTSpace when needed. Textures support mipmaps. The default trilinear filter takes up to eight samples along the major axis at oblique angles. Metallic highlights use a lookup table to compensate for microfacet multiple scattering.

**Render → Contact radius** controls dynamic contact occlusion. Its default range is 8% of the scene radius. Only visible opaque depth contributes. Set it to zero to keep texture occlusion alone.

Per-pixel depth peeling composites the nearest eight transparent layers in linear HDR before the display transform. Deeper layers are dropped. Equal depths cannot be separated. Glass refracts a screen image of the opaque scene and falls back to the environment outside the image. It cannot trace multiple interfaces. Skinning and direct FBX loading remain unsupported. See [material algorithms and limits](https://github.com/Jianqoq/tileink/blob/main/docs/native/surface-materials.md).
