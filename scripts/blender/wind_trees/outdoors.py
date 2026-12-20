"""Natural canopy illumination from a packed equirectangular EXR plus a broad key."""

from pathlib import Path
import bpy
from mathutils import Vector


def outdoor(scene, yaw=1.36, strength=0.52, power=3.8):
    world = scene.world.node_tree
    tex = world.nodes.new("ShaderNodeTexEnvironment")
    path = Path(__file__).resolve().parent / "maps" / "lythwood_field_4k.exr"
    env = bpy.data.images.load(str(path), check_existing=True)
    if not env.packed_file:
        env.pack()
    tex.image = env
    tex.location = (-656, 210)
    f = world.nodes.new("ShaderNodeMapping")
    f.location = (-924, 210)
    f.inputs["Rotation"].default_value.z = yaw
    coord = world.nodes.new("ShaderNodeTexCoord")
    coord.location = (-1204, 210)
    world.links.new(coord.outputs["Generated"], f.inputs["Vector"])
    world.links.new(f.outputs["Vector"], tex.inputs["Vector"])
    bg = world.nodes.get("Background")
    world.links.new(tex.outputs["Color"], bg.inputs["Color"])
    bg.inputs["Strength"].default_value = strength
    sun = next(o for o in scene.objects if o.type == "LIGHT" and o.data.type == "SUN")
    sun.data.energy = power
    sun.data.color = (1.0, 0.907, 0.793)
    sun.data.angle = 0.087
    sun.rotation_euler = Vector((0.94, 0.43, -0.79)).to_track_quat("-Z", "Y").to_euler()


def analytic(scene):
    """An original sky without landscape imagery. The daylight key is a Sun."""
    import numpy as np
    from surfaces import noise

    width = 1536
    h = width // 2
    v, u = np.indices((h, width), dtype="f") + 0.5
    v /= h
    u /= width
    z = -np.cos(np.pi * v)
    alt = np.power(np.clip(z * 1.4, 0.0, 1.0), 0.72)
    horizon = np.array([1.92, 2.10, 2.34])
    zenith = np.array([0.36, 0.628, 1.08])
    sky = horizon + (zenith - horizon) * alt[..., None]
    rng = np.random.default_rng(873)
    clouds = (
        noise(u, v, 13, 14, rng)
        + 0.49 * noise(u, v, 31, 29, rng)
        + 0.25 * noise(u, v, 59, 62, rng)
        + 0.145 * noise(u, v, 133, 101, rng)
        + 0.052 * noise(u, v, 294, 215, rng)
    )
    cover = np.clip((clouds - 0.205) * 1.79, 0.0, 1.0) * np.clip(1.0 - alt**3, 0.0, 1.0)
    sky += cover[..., None] * np.asarray([1.17, 1.06, 0.85])
    ground = np.asarray([0.135, 0.161, 0.099])
    fall = np.clip(-z * 6, 0.0, 1.0)
    sky = sky * (1.0 - fall[..., None]) + ground * fall[..., None]
    data = np.ones((h, width, 4), "f")
    data[:, :, :3] = sky
    env = bpy.data.images.new(
        "Analytic daylight  /  no landscape", width=width, height=h, alpha=False, float_buffer=True
    )
    env.file_format = "OPEN_EXR"
    env.pixels.foreach_set(data.ravel())
    env.update()
    env.pack()
    world = scene.world.node_tree
    tex = world.nodes.new("ShaderNodeTexEnvironment")
    tex.location = (-610, 139)
    tex.image = env
    bg = world.nodes.get("Background")
    world.links.new(tex.outputs[0], bg.inputs[0])
    bg.inputs[1].default_value = 0.92
    sun = next(o for o in scene.objects if o.type == "LIGHT" and o.data.type == "SUN")
    sun.data.energy = 4.65
    sun.data.color = (1.0, 0.892, 0.758)
    sun.data.angle = 0.066
    sun.rotation_euler = Vector((0.83, 0.61, -0.74)).to_track_quat("-Z", "Y").to_euler()
