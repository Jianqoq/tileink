# Tileink Studio

This standalone Rust application embeds a live Tileink viewport in a native gfx_ui window. Controls come from the Rust port of Shadcn UI. There is no browser or WebView. The separate Cargo workspace keeps the model parsers, window system and UI dependencies out of the core renderer.

## Run from the Tileink checkout

Keep `gfx_ui_shadcn` next to `tileink`. This workspace was tested with Shadcn revision `1bfe6736`. Cargo uses its matching gfx_ui revision `bd68c421` and patches the transitive Tileink dependency to this checkout. The older local gfx_ui branch can remain unchanged.

```powershell
cargo run --release --manifest-path viewer/Cargo.toml
cargo run --release --manifest-path viewer/Cargo.toml -- "C:\models\scene.glb"
cargo run --release --manifest-path viewer/Cargo.toml --no-default-features --features vulkan
```

The default backend is DX12 on Windows. Choose a single backend per build. Metal needs macOS and Xcode and has not been verified on this Windows host.

## Controls

- Drag the title area around the filename to move the window. Double-click uses native maximize and restore behavior. The buttons request minimize, maximize or restore, and close.
- Choose **Open** to load a model. Parsing takes place off the UI thread. The latest request wins. A parse failure leaves the current scene visible.
- Drag the model to orbit. **Pan** changes dragging to translation. Use the wheel to zoom. **Frame all** fits the scene and **Focus** fits the selected subtree.
- The scene list follows node hierarchy. Hide or show a node with its descendants. **Transform** edits local translation, Y rotation and uniform scale. **Material** edits the first primitive's shared color, metallic and roughness factors. **Variant** cycles the model's named material assignments and the default. Primitives without a mapping retain their defaults.
- **Material → Vertex colors** cycles the model's vertex color sets when multiple sets exist. The default is `COLOR_0`. Primitives without the selected set keep the default.
- **Render** controls exposure, directional and environment light, shadows, resolution, LOD pixel error and G-buffer visualization. **Contact radius** adds contact occlusion from visible surfaces within a fraction of the scene radius. It defaults to 0.08 and accepts 0 to 0.25. Zero disables it. Zero LOD error always uses original geometry. Meshoptimizer can produce a second level for sufficiently large primitives. Its position error is an estimate.
- The status bar shows redraw cadence, CPU submission time, the last retired GPU interval when supported, submitted triangle count before repeated passes, estimated active attachment storage and physical render extent. It does not report total process VRAM.

## Antialiasing

In **Render**, **AA** cycles through FXAA, SMAA 1x High, supported hardware MSAA counts (2×, 4×, 8×), TAA and Off. Unsupported counts are skipped. Studio defaults to FXAA. The library defaults to Off. Each mode uses the same layered PBR path. TAA tracks the camera and independent rigid objects, with up to eight samples on demand. It resets after discontinuous lighting, material and visibility changes. [Implementation and limitations](../docs/native/physical-lighting.md).

Use one `Renderer3D` per independent view. A window may composite both of these with `Canvas::push_viewport` and still render its UI independently.

```rust
let mut left = Renderer3D::new(&context);
let mut right = Renderer3D::new(&context);
left.set_anti_aliasing(AntiAliasing::Fxaa);
right.set_anti_aliasing(AntiAliasing::Off);
```

Measure [quality, GPU time and memory](../docs/native/aa-comparison.md) with `cargo run --release --manifest-path viewer/Cargo.toml --example aa_compare`. Append `-- path/to/model.glb` for a custom asset. Use `--no-default-features --features vulkan` before the argument separator for Vulkan.

## Asset coverage

| Format | Supported | Limits |
| --- | --- | --- |
| glTF 2.0, GLB | Default or first static scene, transforms, instances, triangles, strips and fans, PNG and JPEG, local and data URIs, multiple vertex color sets, MikkTSpace tangent generation, four UV sets, mipmaps, up to 8× anisotropic filtering and [layered materials](../docs/native/surface-materials.md) | Linear HDR blending keeps the nearest eight transparent depths per pixel. Refraction samples the opaque scene. Unsupported required extensions and skinned meshes are rejected. Animation and morphs use the base pose. The viewer supplies its own lighting. |
| OBJ and MTL | Groups, indexed faces, UVs, normals, diffuse color, opacity, diffuse textures and a roughness estimate from Ns | Triangulation is intended for convex faces. Material libraries and textures must stay inside the selected directory. |
| STL | Binary and ASCII, including missing facet normals | Flat geometry in file coordinates. STL supplies no standardized units or PBR materials. |
| FBX | No direct import | Export the static scene as GLB first. |

## Verification

```powershell
cargo test --release --manifest-path viewer/Cargo.toml -- --test-threads=1
cargo test --release --test native_viewport --test physical_lighting --test surface_materials --test core_materials -- --test-threads=1
cargo run --release --manifest-path viewer/Cargo.toml -- --smoke
```

The smoke test drives the actual window and saves screenshots to `viewer/target/studio-*.png`. Screenshot readback is limited to automation. The ordinary viewport passes the same-device texture to Canvas. The test checks gestures by comparing central pixels and checks the status bar after resize. Native window move loops are excluded from synthetic input by gfx_ui.

The [review report](../docs/native/viewer-review.md) covers the renderer before integration. Native allocation identities now detect duplicate host wrappers and feedback across graph frames, with indexed lookups for large binding lists. Material-count changes retain scratch storage. In a 960 × 640 DX12 workload with 255 and 256 alternating materials on an RTX 4090, four 90-frame measured runs after ten warm-up frames each gave median frame times of 4.36–4.98 ms before these changes and 2.02–2.15 ms after. These numbers include GPU completion and apply to that specific workload.
