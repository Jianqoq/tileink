"""Check the scene-linear/environment and sRGB/atlas contracts with Blender buffers."""
from pathlib import Path
import sys
import tempfile

import bpy
import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parent))
from tileink.scene import SceneCache


def check_pixels(directory):
    scene = bpy.context.scene
    obj = bpy.context.active_object
    mat = bpy.data.materials.new("Color probe")
    if mat.node_tree is None:
        mat.use_nodes = True
    tree = mat.node_tree
    texture = tree.nodes.new("ShaderNodeTexImage")
    tree.links.new(texture.outputs["Color"], tree.nodes["Principled BSDF"].inputs["Base Color"])
    world = scene.world.node_tree
    env = world.nodes.new("ShaderNodeTexEnvironment")
    bg = world.nodes["Background"]
    world.links.new(env.outputs["Color"], bg.inputs["Color"])
    bg.inputs["Strength"].default_value = 2.0
    cache = SceneCache(directory)
    images = []
    for space, floating in [("sRGB", False), ("Non-Color", False), ("Linear Rec.709", True)]:
        image = bpy.data.images.new("Test", width=1, height=2, alpha=True, float_buffer=floating)
        image.colorspace_settings.name = space
        values = np.array([[128, 64, 10, 71], [0, 11, 255, 255]], dtype="f") / 255
        if floating:
            values[1, 2] = 3.5
            image.alpha_mode = "STRAIGHT"
        image.pixels.foreach_set(values.ravel())
        image.update()
        texture.image = image
        env.image = image
        surface, _ = cache.material(obj, mat, images)
        info = images[surface["texture"]]
        encoded = np.fromfile(directory / f"{info['id']}.rgba", dtype=np.uint8).reshape(-1, 4)
        expected = values.copy()
        linear = values[:, :3].copy()
        if space == "sRGB":
            linear = np.where(linear <= 0.04045, linear / 12.92, ((linear + 0.055) / 1.055) ** 2.4)
        else:
            expected[:, :3] = np.where(linear < 0.0031308, 12.92 * linear, 1.055 * linear ** (1 / 2.4) - 0.055)
        np.testing.assert_array_equal(encoded, (expected.clip(0, 1) * 255).round().astype("u1"))
        cache.world(scene.world)
        sky = np.fromfile(directory / "environment.f32", dtype="<f4").reshape(2, 3)
        np.testing.assert_allclose(sky, linear[::-1] * 2, rtol=2e-6, atol=1e-7)
        print(space, "atlas", encoded[0].tolist(), "environment", sky[1].tolist())


with tempfile.TemporaryDirectory() as temp:
    check_pixels(Path(temp))
