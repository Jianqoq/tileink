# Replay checks

Run the commands below from [tileink_runtime](https://github.com/Jianqoq/tileink_runtime) with Tileink checked out as `../tileink`. The game and test driver live with the runtime. Keep the games’ local assets in that checkout.

Compare native output with a candidate reconstruction mode. The [previous measurements](coast-performance.md) predate the unlit baseline and are unsuitable as regression thresholds for current builds.

Run `./scripts/check_temporal.ps1 -Backend dx12 -Rounds 5` or `./scripts/check_temporal.ps1 -Backend vulkan -Rounds 5` from the runtime repository root. Use Python 3 with NumPy and a release-capable Rust toolchain. The driver writes to `target/quality-<backend>`. Run devices sequentially. A saved game graphics profile may override the scene. Verify the attachment totals and disable overrides in the benchmark account before comparing. A previously built Breakwater quality executable can be supplied with `-Executable`.

The runner starts the Breakwater project with its Studio playback implementation. It waits for the streaming workers, draws 20 warmup frames and times 90 draws with a fixed scene clock. Peak managed process memory and GPU times come from the active backend. One static image and 16 forward-motion frames follow. The timing excludes readback, simulation and presentation. It measures steady viewport throughput. It cannot predict interactive window latency. The script alternates run order, uses medians for timing and compares the last captures to a 2 × 2 spatial supersampling reference.

The quality example accepts a scene, output prefix and mode. Use `off` for the baseline. The candidate modes are `fsr`, `fsr2`, `dlss` and `dlaa`. Install the corresponding upscaler first. Compare each with a separate `ssaa` reference. Use `live` on both sides of a simulation comparison. It advances playback by one 60 Hz tick for every warmup, timed and motion frame, including simulation in the wall time. Its static capture is the last timed pose. The regular run freezes the clock until the motion sequence. Use `sail-fsr` to drive the boat with native FSR, or `sail-trains` to also enable the experimental wave simulation. Unknown modes are rejected so an obsolete preset cannot silently record the default view.

## Input contract

A capture prefix supplies one `.rgba` file, one `.raw` movie and one `.jsonl` log. Images contain tightly packed RGBA8 in row order. The final JSON object has positive finite `wall` in frames/s, `gpu` in milliseconds and `vram` in bytes. Additional descriptive lines may precede it. An optional `runs` array provides repeated timing logs. Invoke `python -B scripts/image_quality.py target/quality-dx12/check.json` to repeat analysis without rendering. A failed limit returns 1. Invalid or incomplete input raises a diagnostic. Run `python -B scripts/test_image_quality.py` for synthetic controls.

Use the same configuration with a different camera or scene by replacing the prefixes and region rectangles. The format supports another backend's lossless movie as the reference. Use `maximum`, `changed` and `mae` to check static image parity and `motion` for sequence parity. Reference and candidate camera paths must be synchronized. The native-vs-supersampled test checks quality, whereas comparing the same mode across backends checks consistency.

## Measurements

- RGB mean absolute error, maximum absolute error and pixels with at least one channel differing by 3 or more are computed on the static view.
- A three-step search estimates integer motion over 8 × 8 reference blocks within seven pixels. The temporal score measures changes in candidate luminance error along that trajectory. Flicker measures changes in that residual. These scores include correspondence errors, particularly at occlusions and in water.
- Edge sharpness is the ratio of summed gradient magnitudes at reference edges. Values above one can indicate oversharpening. Missing edges count gradients under 35 percent of the reference magnitude. The trail metric measures signed excess error toward a recently departed high-contrast feature. It can also respond to legitimate differences in edge coverage.
- The example configuration tests a wall, a post, window frames, water, the shoreline and distant buildings. Positive allowances are relative ceilings. Negative allowances are relative floors. A zero reference therefore demands zero error for a ceiling. Limits are experiment settings. They do not replace human image review.
- With the same capture format, the analysis stage adds no work to the rendering loop. The slower supersampled run is a separate reference. No automatic score establishes visual equivalence.

## Headland playback

Run `cargo run --release --manifest-path games/headland/Cargo.toml --features desktop --example quality -- trail target/trail`. Append `sprint 1080` to run toward the second beacon or `storm` to advance the sky by half a day and transition the weather. These captures read the 3D viewport before the HUD is composited.
