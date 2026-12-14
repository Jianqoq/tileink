# Tidewatch

A working Tileink Studio scene for checking narrow rigging, soft shadows, sky irradiance, surface reflections and the spectral ocean. The assembled model contains 2,386,179 triangles. The 168,317-triangle vessel keeps its original rigging, sails and deck fittings. Two scanned shore assets supply the remaining geometry. All three assets retain the 4K source maps.

## Open the prepared project

Extract the archive and keep the three asset folders next to `Tidewatch.gltf`. Open `Tidewatch.tkscene` in Studio. Select Game to use the saved camera, or orbit the Scene view. Open `Stern.tkscene` to inspect deck fittings and shadows up close. `Evening.tkscene` uses the lighting of the thin geometry performance test.

Open `Live.tkscene` to see the dynamic probe grid or `Baked.tkscene` for the saved four-bounce solution. `Hybrid.tkscene` enables main-light shadow rays, reflections and indirect light. The ocean has independent reflection controls in **Water**.

## Rebuild from source

Run from the repository root on Windows. The script downloads the original assets into `target/tide` and verifies their SHA-256 digests before assembly. It reuses valid local files. The files are large and intentionally outside version control.

```powershell
python examples/tidewatch/prepare.py
cargo build --release --manifest-path viewer/Cargo.toml --example light_study
foreach ($p in @(@('sunlit','Tidewatch'),@('stern','Stern'),@('evening','Evening'))) {
    $env:TILEINK_STUDY = "examples/tidewatch/$($p[0]).json"
    $env:TILEINK_SCENE = "target/tide/$($p[1]).tkscene"
    & viewer/target/release/examples/light_study.exe target/tide/Tidewatch.gltf "target/tide/$($p[1]).png" 1440 940
}
```

Use `--no-default-features --features vulkan` for Vulkan. To bake a copy set `TILEINK_BAKE` to 4 and choose a separate `TILEINK_SCENE` path. Baking traces four bounces on the GPU and reads back the completed probe grid. For live GI, enable **Render → Lighting → Dynamic GI**. Both modes use material factors and undeformed meshes for indirect transport. They retain the rasterized textures for the final surfaces.

The vessel is a static prop. The water shader supplies the ocean. Buoyancy, wakes and cloth simulation are outside this scene. At rest TAA resolves coverage across 16 jitter positions. Extremely thin ropes may still drop out in motion. See [the timing report](../../docs/native/thin-geometry.md) in the source tree.

## Trace a still

In Studio use **Render → Lighting → Ray tracing… → Export image…**. Use the following commands for a reproducible headless capture. Camera paths use the saved atmosphere, wave phase and water level. Reflection and refraction rays can reach geometry outside the viewport. Viewport post effects and overlays are excluded.

```powershell
$env:TILEINK_STUDY = "examples/tidewatch/stern.json"
$env:TILEINK_PATH_SAMPLES = "64"
$env:TILEINK_PATH_DEPTH = "5"
& viewer/target/release/examples/light_study.exe target/tide/Tidewatch.gltf target/tide/stern.png 1152 752
$env:TILEINK_PATH_SAMPLES = $null
$env:TILEINK_PATH_DEPTH = $null
```

Choose a filename ending in `.exr` to save untonemapped linear HDR. To recreate the live and hybrid scenes, copy `sunlit.json` and add `"dynamic_gi": true` or the three fields `"ray_shadows": true`, `"ray_reflections": true` and `"ray_gi": true` inside `lighting`. Set `TILEINK_STUDY` and `TILEINK_SCENE` to the new preset and destination before running the example.

## Asset credits

[Ship Pinnace](https://polyhaven.com/a/ship_pinnace), [Coastal Cliff 04](https://polyhaven.com/a/coastal_cliff_04) and [Coast Rocks 01](https://polyhaven.com/a/coast_rocks_01) come from Poly Haven under [CC0](https://polyhaven.com/en/license). Tileink supplies the arrangement, transforms, camera, lighting, water and render settings. Source paths and file hashes are pinned in `assets.sha256`.
## Realtime ray reconstruction

For a moving-camera comparison set `$env:TILEINK_ORBIT_STEP = "0.001"` and `$env:TILEINK_STEP = "0.0166667"` before running the study. It captures the 24th frame, advancing yaw in radians and the ocean in seconds per frame. Clear both variables to repeat the static view.

The Hybrid scene enables three ray effects. See [the reconstruction setup](../../docs/native/ray-lighting.md) to install NRD and optionally DLSS RR. Without the native SDKs you see the raw traced samples. In Studio open **Render → Lighting → Ray tracing…**. On compatible hardware select **DLSS Ray Reconstruction** and use **Auto**, **D**, **E** or **F**. The model selection is a driver hint. The renderer skips ordinary TAA in this mode. To request it in a study preset, add `"dlss_rr": true, "rr_model": "Auto"` inside `lighting` along with the ray effects. The archive contains no SDK or runtime binaries.

For virtual geometry set `"lod": 1.0` in `lighting` to request a one-pixel error threshold on eligible rigid surfaces. Zero keeps the original mesh. To try the same scene with DLSS Super Resolution, add `"dlss_sr": "Quality"` or select **Balanced** or **Performance** in Studio. SR also works with the ray switches off. The final canvas stays at the chosen display size. See [the profile and limitations](../../docs/native/geometry-performance.md).
