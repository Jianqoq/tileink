"""Warm OptiX comparison. Optionally save the last linear frame outside the timer."""
import argparse
import bpy
import json
from pathlib import Path
import sys
import time

parser = argparse.ArgumentParser()
parser.add_argument('specs', nargs='+', metavar='WIDTHxHEIGHTxSPPxRUNS')
parser.add_argument('--linear', type=Path, help='new directory for RGB32F and EXR captures')
parser.add_argument('--seed', type=int, help='use an independent seed when comparing with a reference')
args = parser.parse_args(sys.argv[sys.argv.index('--')+1:])
if args.linear:
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    from blender_scene import floats
    args.linear = args.linear.resolve()
    args.linear.mkdir(parents=True)

scene = bpy.context.scene
prefs = bpy.context.preferences.addons["cycles"].preferences
prefs.compute_device_type = 'OPTIX'
prefs.get_devices()
for device in prefs.devices:
    device.use = device.type == 'OPTIX'
if not any(d.use for d in prefs.devices):
    raise RuntimeError('OptiX GPU required')
scene.render.engine = 'CYCLES'
scene.cycles.device = 'GPU'
scene.cycles.use_denoising = False
scene.cycles.use_adaptive_sampling = False
scene.render.use_persistent_data = True
scene.render.resolution_percentage = 100
scene.frame_set(1)
if args.seed is not None:
    scene.cycles.seed = args.seed
if args.linear:
    scene.render.image_settings.file_format = 'OPEN_EXR'
    scene.render.image_settings.color_depth = '32'
    scene.render.image_settings.color_mode = 'RGBA'
for spec in args.specs:
    w,h,spp,count = map(int,spec.split('x'))
    scene.render.resolution_x = w
    scene.render.resolution_y = h
    scene.cycles.samples = spp
    for i in range(count+1):
        begin = time.perf_counter()
        if 'FINISHED' not in bpy.ops.render.render(write_still=False):
            raise RuntimeError('Cycles render interrupted')
        elapsed = 1000 * (time.perf_counter() - begin)
        print('CYCLES_TIMING',json.dumps(dict(w=w,h=h,spp=spp,run=i,
              bounces=scene.cycles.max_bounces,ms=elapsed)),flush=True)
    if args.linear:
        path = args.linear / f'{spec}.exr'
        bpy.data.images['Render Result'].save_render(str(path), scene=scene)
        floats(path, path.with_suffix('.rgb'))
