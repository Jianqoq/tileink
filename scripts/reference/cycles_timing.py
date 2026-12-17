"""Warm OptiX comparison on a saved Blender scene. No file I/O in the loop."""
import bpy
import json
import sys
import time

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
for spec in sys.argv[sys.argv.index('--')+1:]:
    w,h,spp,count = map(int,spec.split('x'))
    scene.render.resolution_x = w
    scene.render.resolution_y = h
    scene.cycles.samples = spp
    for i in range(count+1):
        begin = time.perf_counter()
        bpy.ops.render.render(write_still=False)
        print('CYCLES_TIMING',json.dumps(dict(w=w,h=h,spp=spp,run=i,
              bounces=scene.cycles.max_bounces,ms=1000*(time.perf_counter()-begin))),flush=True)
