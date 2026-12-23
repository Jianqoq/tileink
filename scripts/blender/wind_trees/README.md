# Wind trees for Blender

Generate a clearing or an individual tree with Blender 5.3.1. The authoring program uses the bundled Python and NumPy, Blender's voxel remesher and built-in Geometry Nodes. No tree generator, startup script or external modifier is required to open the saved scene. The source maps and generated scenes are local artifacts. They are intentionally excluded from Git.

From this directory, using a separate Python 3.11+ for asset verification, run

```powershell
python maps.py --fetch
blender --factory-startup -b --disable-autoexec --python-exit-code 1 -P author.py -- --output work/Grove.blend
blender --factory-startup -b --disable-autoexec --python-exit-code 1 -P author.py -- --specimen Oak --macro --oak-seed 741 --output work/Oak.blend
```

Use new output names. Authoring starts with an empty scene and saves a compressed file and a matching JSON file. Default authoring includes an oak, a pine and the meadow. `--draft` reduces density for iteration. `--macro` adds fine geometry on the lower trunk and main branch unions. For closeups build one specimen at a time. These assets are heavy. A single detailed trunk can contain over 25 million triangles.

- `--specimen` accepts `Oak`, `Pine` and `Willow`. The seed for each tree can be set via `--oak-seed`, `--pine-seed` or `--willow-seed`. `--seed` sets the starting seed. `--grass-seed` controls the meadow. Seeds range from 0 to 999999.
- Select **Framework** under **01 SPECIMENS**. The **Habit** modifier adjusts seed, variation, spread and height without changing topology. Regenerate to change the actual branching structure. The **Breeze** modifier controls strength, flexibility, leaf flutter, direction, phase and loop length. Changes propagate to the lateral wood and leaves through property drivers. The default period is 144 frames at 24 fps.
- The default sky is procedural. The distant woodland consists of real mesh instances. `--no-woodlot` excludes it. For an optional photographic world, run `python maps.py --fetch --field-light` and pass `--field-light` to the author.
- The tree frame is one closed surface. A distance field on the surface blends branch-aligned UVs into rest-space projections across UV chart boundaries. The same weights drive relief, color, roughness and bump. The Tileink bridge reads the simpler direct albedo output and the real displaced mesh. It does not evaluate the full Cycles material graph.

## Focused verification

Use `python -B test_growth.py` with NumPy for branch end, periodic UV and connected seam tests. For the files generated above, run

```powershell
blender --factory-startup -b --disable-autoexec work/Grove.blend --python-exit-code 1 -P validate.py -- work/proof.json
blender --factory-startup -b --disable-autoexec work/Oak.blend --python-exit-code 1 -P inspect_fork.py -- work/closeup locked raw color
blender --factory-startup -b --disable-autoexec work/Grove.blend --python-exit-code 1 -P film.py -- --out work/frames --samples 24
```

Validation reopens the file and checks packing, connectivity, exposed chart boundaries, attachment positions, wind, seed edits and loop closure. The camera 14 study writes a fixed-light Cycles image, an albedo pass, a primary-UV grid and the local stretching distribution. The grid measures only the underlying UVs. The material also blends over chart boundaries. `film.py` defaults to OptiX and accepts `--device CPU`. Use an empty output directory for each take because existing frames are skipped.

To exercise the renderer's native pose path on an isolated specimen, build and unpack the [Blender extension](../README.md). Open the generated scene in a background process with `-P verify_tileink.py -- path/to/unpacked-parent dx12 Oak work/native`. The parent contains the `tileink` package. Use `vulkan` for the other backend. This checks the continuity of pose identifiers and exported history flags in two native RAW renders.

## CC0 source maps

The [Poly Haven asset license](https://polyhaven.com/license) covers [Jolcham Oak Bark 01](https://polyhaven.com/a/jolcham_oak_bark_01) and [Bark Willow 02](https://polyhaven.com/a/bark_willow_02) by Charlotte Baglioni, [Knotted Pine Bark](https://polyhaven.com/a/knotted_pine_bark) by Dimitrios Savva and the optional [Lythwood Field](https://polyhaven.com/a/lythwood_field) world. `maps.py` verifies file size and SHA-256 against `maps.json`. It downloads missing files only with `--fetch`.

The oak, willow and pine forms are original procedural studies. Useful visual references include the [branch collar and bark ridge](https://yardandgarden.extension.iastate.edu/faq/where-should-pruning-cut-be-made-when-removing-branch) and the NC State pages for [oak](https://plants.ces.ncsu.edu/plants/quercus-robur/), [willow](https://plants.ces.ncsu.edu/plants/salix-babylonica/) and [pine](https://plants.ces.ncsu.edu/plants/pinus-sylvestris/).

## Geometry detail

Export the original mesh and its GPU wind bindings. Use the renderer's geometry detail setting for continuous LOD or original geometry. Changing the ray acceleration backend alone does not enable simplification. See [wind rig detail and residency](../../../plugins/wind/README.md#continuous-detail).
