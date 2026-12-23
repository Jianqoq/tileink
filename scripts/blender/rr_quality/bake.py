"""Build independent, immutable reference images from a factory-startup Blender."""
import argparse
import hashlib
import json
from pathlib import Path
import sys

import bpy

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import cases
import scenes


def bake(output, names):
    output.mkdir(parents=True, exist_ok=False)
    prefs = bpy.context.preferences.addons["cycles"].preferences
    prefs.compute_device_type = "OPTIX"
    prefs.refresh_devices()
    for device in prefs.devices:
        device.use = device.type == "OPTIX"
    gpus = [device.name for device in prefs.devices if device.use]
    if not gpus:
        raise RuntimeError("An OptiX device is required to regenerate the reference set")
    manifest = dict(blender=bpy.app.version_string, devices=gpus, engine="CYCLES",
                    samples=cases.CYCLES_SPP, bounces=cases.BOUNCES, filter="BOX",
                    size=cases.SIZE, denoising=False, adaptive=False, images={})
    for name in names:
        overrides = cases.REFERENCE_OVERRIDES.get(name, {})
        if overrides:
            manifest.setdefault("overrides", {})[name] = overrides
        poses = cases.POSES[name]
        scene = scenes.create(name)
        render, cycles = scene.render, scene.cycles
        render.engine = "CYCLES"
        render.resolution_x, render.resolution_y = cases.SIZE
        render.resolution_percentage = 100
        render.use_motion_blur = render.use_compositing = render.use_simplify = False
        cycles.device = "GPU"
        cycles.samples = overrides.get("samples", cases.CYCLES_SPP)
        cycles.use_adaptive_sampling = cycles.use_denoising = False
        cycles.pixel_filter_type = "BOX"
        cycles.seed, cycles.use_animated_seed = overrides.get("seed", 17), False
        cycles.max_bounces = cases.BOUNCES
        cycles.diffuse_bounces = cycles.glossy_bounces = cycles.transmission_bounces = cases.BOUNCES
        cycles.sample_clamp_direct = cycles.sample_clamp_indirect = 0.
        fmt = render.image_settings
        fmt.file_format, fmt.color_mode = "OPEN_EXR", "RGB"
        fmt.color_depth, fmt.exr_codec = overrides.get("depth", "16"), "ZIP"
        for frame in sorted(set(poses.values())):
            scenes.pose(name, frame)
            file = output / cases.ref_name(name, frame)
            print("Rendering", file.name, flush=True)
            render.filepath = str(file)
            if bpy.ops.render.render(write_still=True) != {"FINISHED"}:
                raise RuntimeError(file)
            manifest["images"][file.name] = hashlib.sha256(file.read_bytes()).hexdigest()
    (output / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--case", nargs="+", choices=cases.POSES)
    args = parser.parse_args(sys.argv[sys.argv.index("--")+1:])
    bake(args.output.resolve(), dict.fromkeys(cases.select_cases(args.case, baking=True)))
