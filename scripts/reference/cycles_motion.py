"""Time a matching 1 SPP motion cycle in Blender's background Cycles renderer.

Run through Blender with --background --factory-startup --disable-autoexec
--python-exit-code 1 --python scripts/reference/cycles_motion.py --
LIBRARY OUTPUT.csv [--poses 24]. No scene files are modified.
"""
import argparse
import csv
import json
import math
from pathlib import Path
import sys
import time

import bpy
from mathutils import Matrix, Vector


def setup(source, name):
    meta = json.loads((source / 'scene.json').read_text())
    [blend] = source.glob('*.blend')
    bpy.ops.wm.open_mainfile(filepath=str(blend), load_ui=False, use_scripts=False)
    scene = bpy.context.scene
    scene.frame_set(1)
    prefs = bpy.context.preferences.addons['cycles'].preferences
    prefs.compute_device_type = 'OPTIX'
    prefs.get_devices()
    for device in prefs.devices:
        device.use = device.type == 'OPTIX'
    [gpu] = [d.name for d in prefs.devices if d.use]
    scene.render.engine = 'CYCLES'
    scene.cycles.device = 'GPU'
    scene.cycles.use_denoising = False
    scene.cycles.use_adaptive_sampling = False
    scene.cycles.samples = 1
    scene.render.use_persistent_data = True
    scene.render.resolution_percentage = 100
    if (scene.cycles.max_bounces != 6 or scene.render.resolution_x != meta['width']
            or scene.render.resolution_y != meta['height'] or meta['bounces'] != 6):
        raise ValueError('mismatched Cycles export')
    [camera] = meta['cameras']
    eye, center = Vector(camera['eye']), Vector(camera['target'])
    cam = scene.camera
    cam.animation_data_clear()
    world = scene.world.node_tree
    world.animation_data_clear()
    [rotation] = [n.inputs['Rotation'] for n in world.nodes if n.type == 'MAPPING']
    lamp = bpy.data.materials.get('Softbox')
    strength = None
    if lamp:
        strength = lamp.node_tree.nodes['Principled BSDF'].inputs['Emission Strength']
    selected = {m['name'] for m in meta['meshes']
                if not any(m.get('emission', []))
                and (name == 'atrium' or m['name'].startswith('Asset '))}
    models = []
    seen = set()
    for obj in scene.objects:
        if obj.type != 'MESH':
            continue
        materials = {m.name for m in obj.data.materials if m}
        if selected & materials:
            if not materials <= selected or obj.parent is not None:
                raise ValueError(f'cannot animate only part of {obj.name}')
            models.append((obj, obj.matrix_world.copy()))
            seen.update(materials)
    if not models or seen != selected:
        raise ValueError(f'moving material mismatch {seen ^ selected}')

    def draw(tick):
        angle = math.tau * tick / 120
        s, c = math.sin(angle), math.cos(angle)
        cam.location = center + (Matrix.Rotation(0.09 * s, 3, 'Z') @ (eye - center)) * (1 - .025 * (1 - c))
        cam.rotation_euler = (center - cam.location).to_track_quat('-Z', 'Y').to_euler()
        rotation.default_value[2] = -(camera['environment_yaw'] + .35 * s)
        if strength is not None:
            strength.default_value = camera.get('key_light', 1) * (1 + .25 * s)
        model = Matrix.Translation(center) @ Matrix.Rotation(-.12 * s, 4, 'Z') @ Matrix.Translation(-center)
        for obj, initial in models:
            obj.matrix_world = model @ initial
        if 'FINISHED' not in bpy.ops.render.render(write_still=False):
            raise RuntimeError('Cycles render interrupted')
    return draw, gpu


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('library', type=Path)
    parser.add_argument('output', type=Path)
    parser.add_argument('--poses', type=int, default=24)
    parser.add_argument('--scenes', nargs='+', default=['atrium', 'lounge', 'car', 'watch'])
    parser.add_argument('--heights', nargs='+', type=int, default=[1080, 1440, 2160])
    args = parser.parse_args(sys.argv[sys.argv.index('--') + 1:])
    if args.poses <= 0 or 120 % args.poses:
        parser.error('pose count must divide 120')
    with args.output.open('x', newline='') as stream:
        writer = csv.writer(stream, lineterminator='\n')
        writer.writerow(['scene', 'height', 'gpu', 'blender', 'phase', 'tick', 'wall_ms'])
        for height in args.heights:
            for name in args.scenes:
                draw, gpu = setup((args.library / f'{name}-{height}').resolve(), name)
                for i in range(-4, args.poses):
                    tick = (i * (120 // args.poses)) % 120
                    start = time.perf_counter()
                    draw(tick)
                    ms = (time.perf_counter() - start) * 1000
                    writer.writerow([name, height, gpu, bpy.app.version_string,
                                     'warmup' if i < 0 else 'measure', tick, round(ms, 6)])
                    stream.flush()
                print('CYCLES_MOTION', name, height, gpu, flush=True)


if __name__ == '__main__':
    main()
