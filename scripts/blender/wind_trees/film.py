"""Render the 144-frame native 1080p motion study from the clearing scene."""

from pathlib import Path
import argparse
import sys
import time
import bpy


def render(args):
    sc = bpy.context.scene
    directory = Path(args.out).resolve()
    directory.mkdir(parents=True, exist_ok=True)
    sc.render.engine = "CYCLES"
    sc.render.fps = 24
    sc.render.resolution_x = 1920
    sc.render.resolution_y = 1080
    sc.render.resolution_percentage = 100
    sc.render.image_settings.file_format = "PNG"
    sc.render.image_settings.color_mode = "RGB"
    sc.render.filepath = str(directory / "wind-####")
    sc.render.use_persistent_data = True
    sc.render.use_overwrite = False
    sc.render.use_motion_blur = False
    sc.cycles.use_adaptive_sampling = True
    sc.cycles.adaptive_threshold = 0.018
    sc.cycles.adaptive_min_samples = 8
    sc.cycles.samples = args.samples
    sc.cycles.use_denoising = True
    sc.cycles.denoiser = "OPENIMAGEDENOISE"
    sc.cycles.denoising_input_passes = "RGB_ALBEDO_NORMAL"
    prefs = bpy.context.preferences.addons["cycles"].preferences
    if args.device != "CPU":
        prefs.compute_device_type = args.device
        prefs.refresh_devices()
        for d in prefs.devices:
            d.use = d.type == args.device
        if not any(d.use for d in prefs.devices):
            raise RuntimeError("No compatible device for " + args.device)
        sc.cycles.device = "GPU"
        sc.cycles.denoising_use_gpu = True
    else:
        sc.cycles.device = "CPU"
    sc.frame_start = args.first
    sc.frame_end = args.last
    sc.timeline_markers.clear()
    shots = [(1, 1), (37, 14), (73, 5), (109, 4)]
    if args.camera:
        shots = [(1, args.camera)]
    for frame, index in shots:
        cam = next(c for c in sc.objects if c.type == "CAMERA" and c.name.startswith(f"{index:02} "))
        if index == 5:
            cam.data.dof.aperture_fstop = 16.0
            cam.data.lens = 58.0
        marker = sc.timeline_markers.new(cam.name, frame=frame)
        marker.camera = cam
        if frame <= args.first:
            sc.camera = cam
    sc.frame_set(args.first)
    start = time.perf_counter()
    print("Rendering", sc.render.filepath, args.first, args.last, sc.camera.name, flush=True)

    def on_frame(scene, *_):
        print(
            "FRAME", scene.frame_current, scene.camera.name, round(time.perf_counter() - start, 2), flush=True
        )

    bpy.app.handlers.render_write.append(on_frame)
    try:
        if bpy.ops.render.render(animation=True) != {"FINISHED"}:
            raise RuntimeError("Could not render motion study")
    finally:
        bpy.app.handlers.render_write.remove(on_frame)
    for f in range(args.first, args.last + 1):
        p = directory / f"wind-{f:04}.png"
        with p.open("rb") as fp:
            head = fp.read(24)
            assert head[:8] == b"\x89PNG\r\n\x1a\n" and head[16:24] == b"\x00\x00\x07\x80\x00\x00\x04\x38"


if __name__ == "__main__":
    if not bpy.app.background or not bpy.data.filepath:
        raise RuntimeError("Open the clearing in a separate background process")
    p = argparse.ArgumentParser()
    p.add_argument("--out", required=True)
    p.add_argument("--device", choices=("OPTIX", "CUDA", "CPU", "HIP", "METAL", "ONEAPI"), default="OPTIX")
    p.add_argument("--first", default=1, type=int)
    p.add_argument("--last", default=144, type=int)
    p.add_argument("--samples", default=24, type=int)
    p.add_argument("--camera", type=int)
    params = p.parse_args(sys.argv[sys.argv.index("--") + 1 :])
    if not 1 <= params.first <= params.last <= 144 or params.samples < 8:
        p.error("Use frames 1–144 and at least 8 samples")
    render(params)
