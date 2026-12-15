# Tidewatch

A Studio scene for comparing geometry, base color, sky and water.

## Open the prepared project

Open `Tidewatch.tkscene` in Studio. Select Game to use the saved camera. `Stern.tkscene` and `Evening.tkscene` demonstrate a second viewpoint and a different sky.

## Rebuild from source

Run from the repository root on Windows. The script downloads the original assets into `target/tide` and verifies their SHA-256 digests before assembly. It reuses valid local files. The files are large and intentionally outside version control.

```powershell
python examples/tidewatch/prepare.py
cargo build --release --manifest-path viewer/Cargo.toml --example scene_capture
foreach ($p in @(@('sunlit','Tidewatch'),@('stern','Stern'),@('evening','Evening'))) {
    $env:TILEINK_STUDY = "examples/tidewatch/$($p[0]).json"
    $env:TILEINK_SCENE = "target/tide/$($p[1]).tkscene"
    & viewer/target/release/examples/scene_capture.exe target/tide/Tidewatch.gltf "target/tide/$($p[1]).png" 1440 940
}
```

Use `--no-default-features --features vulkan` for Vulkan.

The vessel is a static prop. The water shader supplies the ocean. Buoyancy, wakes and cloth simulation are outside this scene. Extremely thin ropes may still drop out in motion. See [the timing report](../../docs/native/thin-geometry.md) in the source tree.

## Asset credits

[Ship Pinnace](https://polyhaven.com/a/ship_pinnace), [Coastal Cliff 04](https://polyhaven.com/a/coastal_cliff_04) and [Coast Rocks 01](https://polyhaven.com/a/coast_rocks_01) come from Poly Haven under [CC0](https://polyhaven.com/en/license). Tileink supplies the arrangement, transforms, camera, sky, water and render settings. Source paths and file hashes are pinned in `assets.sha256`.
For virtual geometry set `"lod": 1.0` in `settings` to request a one-pixel error threshold on eligible rigid surfaces. Zero keeps the original mesh. To try the same scene with DLSS Super Resolution, add `"dlss_sr": "Quality"` or select **Balanced** or **Performance** in Studio. The final canvas stays at the chosen display size. See [the profile and limitations](../../docs/native/geometry-performance.md).
