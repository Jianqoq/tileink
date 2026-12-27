"""RR regression for rigid visibility sets changing without a camera cut."""
import argparse
import hashlib
from pathlib import Path
import sys

import bpy
import numpy as np

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import cases
import metrics

LIMITS = HERE / "rigid_stream.csv"
FRAMES = (1, 8, 24, 25, 30)
REGIONS = dict(full=(0, 0, *cases.SIZE), ribs=(740, 380, 940, 703),
               diagonal=(930, 230, 1230, 865))
PIXELS_SHA = "6c1557b7a8cf372053aede7fbff61e858c86abbce59449300078eb8689234ace"


def bake(path):
    if path.exists():
        raise FileExistsError(path)
    bpy.ops.wm.read_factory_settings(use_empty=True)
    gpu = bpy.context.preferences.addons["cycles"].preferences
    gpu.compute_device_type = "OPTIX"
    gpu.refresh_devices()
    for device in gpu.devices:
        device.use = device.type == "OPTIX"
    if not any(d.use for d in gpu.devices):
        raise RuntimeError("OptiX device required")
    scene = bpy.context.scene
    scene.render.engine = "CYCLES"
    scene.cycles.device = "GPU"
    scene.cycles.seed = 17
    scene.cycles.samples = cases.CYCLES_SPP
    scene.cycles.max_bounces = cases.BOUNCES
    scene.cycles.blur_glossy = 0
    scene.cycles.use_adaptive_sampling = scene.cycles.use_denoising = False
    scene.cycles.pixel_filter_type = "BOX"
    scene.render.resolution_x, scene.render.resolution_y = cases.SIZE
    scene.render.resolution_percentage = 100
    scene.render.image_settings.file_format = "OPEN_EXR"
    scene.render.image_settings.color_depth = "32"
    scene.render.image_settings.exr_codec = "ZIP"
    bpy.ops.object.camera_add(location=(0, 0, 3), rotation=(0, 0, 0))
    scene.camera = bpy.context.object
    camera = scene.camera.data
    camera.sensor_fit = "VERTICAL"
    camera.lens = camera.sensor_height / (2 * np.tan(np.pi/6))
    rows = np.loadtxt(HERE / "rigid_stream.txt")
    for i, (x, y, z, w, h, a, r, g, b) in enumerate([(0, 0, 0, 8, 8, 0, 1, 1, 1), *rows]):
        bpy.ops.mesh.primitive_plane_add(size=1, location=(x, y, z), rotation=(0, 0, a))
        obj = bpy.context.object
        obj.scale = (w, h, 1)
        obj.visible_camera = not i
        mat = bpy.data.materials.new(f"patch {i}")
        obj.data.materials.append(mat)
        mat.use_nodes = True
        nodes = mat.node_tree.nodes
        nodes.clear()
        shader = nodes.new("ShaderNodeEmission" if i else "ShaderNodeBsdfAnisotropic")
        shader.inputs["Color"].default_value = (r, g, b, 1)
        if not i:
            shader.inputs["Roughness"].default_value = 0
        mat.node_tree.links.new(shader.outputs[0], nodes.new("ShaderNodeOutputMaterial").inputs[0])
    path.parent.mkdir(exist_ok=True, parents=True)
    scene.render.filepath = str(path.resolve())
    bpy.ops.render.render(write_still=True)


def reference(path):
    image = bpy.data.images.load(str(path.resolve()), check_existing=False)
    if tuple(image.size) != cases.SIZE:
        raise ValueError("Wrong reference size")
    rgba = np.empty((cases.SIZE[1], cases.SIZE[0], 4), dtype="<f4")
    image.pixels.foreach_get(rgba.ravel())
    rgb = rgba[::-1, :, :3].copy()
    digest = hashlib.sha256(rgb.tobytes()).hexdigest()
    print("Cycles linear RGB SHA256", digest)
    if digest != PIXELS_SHA:
        raise ValueError("Unexpected Cycles pixels")
    return rgb


def measure(folder, ref):
    rows = {}
    for api in cases.BACKENDS:
        for spp in cases.SAMPLES:
            previous = None
            for frame in FRAMES:
                pixels = np.fromfile(folder / f"{api}-{spp}-{frame}.rgba", "<f4")
                rgb = pixels.reshape(*cases.SIZE[::-1], 4)[:, :, :3]
                scores, previous = metrics.measure(rgb, ref, REGIONS, previous)
                for region, score in scores.items():
                    rows[api, spp, "rigid_stream", frame, region] = score
    return rows


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("reference", type=Path)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--bake", action="store_true")
    mode.add_argument("--check", type=Path, metavar="CAPTURES")
    args = parser.parse_args(sys.argv[sys.argv.index("--")+1:])
    if args.bake:
        bake(args.reference)
        reference(args.reference)
        return
    rows = measure(args.check, reference(args.reference))
    limits = metrics.read(LIMITS)
    if limits.keys() != rows.keys():
        raise ValueError("Missing or unexpected rigid stream entries")
    best, regressions = metrics.compare(rows, limits)
    if regressions:
        raise AssertionError(f"{len(regressions)} regressions. First {regressions[:3]}")
    print(f"Passed {len(rows)} regions. Improved entries {sum(best[k] != limits[k] for k in best)}")


if __name__ == "__main__":
    main()
