"""Share a scene-linear latitude/longitude map with Cycles and the native tracer."""
from hashlib import sha256
from math import isfinite, radians

import numpy as np


def map_pixels(rgba):
    # Blender stores the south pole first. DWAB compression may introduce
    # negative undershoots. The world shader applies the same zero floor.
    if rgba.ndim != 3 or rgba.shape[2] != 4 or not np.isfinite(rgba).all():
        raise ValueError('expected finite RGBA panorama')
    pixels = np.maximum(rgba[::-1, :, :3], 0).astype('<f4')
    if not pixels.any():
        raise ValueError('panorama contains no light')
    return pixels


def angles(start, step, count):
    if not all(map(isfinite, (start, step))) or count < 1:
        raise ValueError('expected finite angles and at least one frame')
    return [radians((start % 360 + i * (step % 360)) % 360) for i in range(count)]


def install(world, path, folder):
    import bpy
    image = bpy.data.images.load(str(path.resolve()), check_existing=False)
    if not image.is_float or image.channels != 4:
        raise ValueError('expected a floating point HDR or EXR panorama')
    image.colorspace_settings.name = 'Linear Rec.709'
    image.pack()
    w, h = image.size
    rgba = np.empty((h, w, 4), np.float32)
    image.pixels.foreach_get(rgba.ravel())
    pixels = map_pixels(rgba)
    pixels.tofile(folder/'environment.f32')
    meta = dict(size=[w, h], source=path.name, sha256=sha256(path.read_bytes()).hexdigest(),
                peak=float(pixels.max()))

    tree = world.node_tree
    coords = tree.nodes.new('ShaderNodeTexCoord')
    mapping = tree.nodes.new('ShaderNodeMapping')
    mapping.vector_type = 'VECTOR'
    env = tree.nodes.new('ShaderNodeTexEnvironment')
    env.image = image
    env.interpolation = 'Closest'
    floor = tree.nodes.new('ShaderNodeVectorMath')
    floor.operation = 'MAXIMUM'
    floor.inputs[1].default_value = (0, 0, 0)
    tree.links.new(coords.outputs['Generated'], mapping.inputs['Vector'])
    tree.links.new(mapping.outputs['Vector'], env.inputs['Vector'])
    tree.links.new(env.outputs['Color'], floor.inputs[0])
    tree.links.new(floor.outputs[0], tree.nodes['Background'].inputs['Color'])
    return meta, mapping.inputs['Rotation']
