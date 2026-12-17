"""Measure Cycles sampling noise without mixing edges and material texture into variance.
Run in Blender using the generated .blend as the input, followed by -- and a directory.
"""
import bpy
import json
import numpy as np
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).parent))
from blender_scene import floats


def main(root):
    root.mkdir(parents=True, exist_ok=True)
    scene = bpy.context.scene
    scene.frame_set(1)
    addon = bpy.context.preferences.addons['cycles'].preferences
    addon.compute_device_type = 'OPTIX'
    addon.get_devices()
    if not any(device.type == 'OPTIX' for device in addon.devices):
        raise RuntimeError("OptiX unavailable")
    for device in addon.devices:
        device.use = device.type == 'OPTIX'
    scene.cycles.device = 'GPU'
    scene.cycles.use_adaptive_sampling = False
    scene.cycles.use_denoising = False
    w, h = scene.render.resolution_x, scene.render.resolution_y
    scene.render.image_settings.file_format='OPEN_EXR'
    report = {}
    for samples in (1024,8192):
        pair = []
        for seed in (42,137):
            scene.cycles.samples = samples
            scene.cycles.seed = seed
            path = root/f'cycles-{samples}-{seed}.exr'
            scene.render.filepath = str(path)
            bpy.ops.render.render(write_still=True)
            rgb = path.with_suffix('.rgb')
            floats(path, rgb)
            pair.append(np.fromfile(rgb, dtype='<f4').reshape(h,w,3))
        # Independent equal-variance measurements of exactly the same pixel.
        delta = (pair[0]-pair[1]) @ [0.2126,0.7152,0.0722]
        crop = delta[round(.46*h):round(.75*h),round(.44*w):round(.55*w)]
        report[samples] = dict(sigma=float(np.sqrt(np.mean(delta**2)/2)),
                               center=float(np.sqrt(np.mean(crop**2)/2)),
                               center_mad=float(np.abs(crop).mean()))
        (root/'noise.json').write_text(json.dumps(report,indent=2))
    (root/'scene.json').write_text(json.dumps(dict(width=w,height=h)))


if __name__ == '__main__':
    main(Path(sys.argv[-1]).resolve())
