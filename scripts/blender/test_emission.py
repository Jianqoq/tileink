"""A textured light must not turn into a uniform, default-colored rectangle."""
import sys
from pathlib import Path

import bpy
import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parent))
import tileink


def panel(x, rgb, principled=True):
    bpy.ops.mesh.primitive_plane_add(size=2, location=(x, 0, 0))
    mat = bpy.data.materials.new("Panel")
    if not mat.node_tree:
        mat.use_nodes = True
    bpy.context.object.data.materials.append(mat)
    tree = mat.node_tree
    tex = tree.nodes.new("ShaderNodeTexImage")
    tex.image = bpy.data.images.new("Two stripes", width=16, height=16, alpha=True)
    tex.image.colorspace_settings.name = "sRGB"
    values = np.zeros((16, 16, 4), 'f')
    # Blender starts at the bottom. Leave the lower quarter black to catch
    # an inverted texture or an inverted readback, even on symmetric panels.
    values[4:, :8, :3] = rgb
    values[:, :, 3] = 1
    tex.image.pixels.foreach_set(values.ravel())
    tex.image.update()
    if principled:
        inputs = tree.nodes["Principled BSDF"].inputs
        inputs["Base Color"].default_value = (0, 0, 0, 1)
        inputs["Specular IOR Level"].default_value = 0
        strength, color = inputs["Emission Strength"], inputs["Emission Color"]
    else:
        node = tree.nodes.new("ShaderNodeEmission")
        tree.links.new(node.outputs[0], tree.nodes["Material Output"].inputs["Surface"])
        strength, color = node.inputs["Strength"], node.inputs["Color"]
    strength.default_value = 4
    color.default_value = (0, 0, 1, 1)
    tree.links.new(tex.outputs["Color"], color)
    return mat, tex, color


def check(backend):
    bpy.ops.wm.read_factory_settings(use_empty=True)
    scene = bpy.context.scene
    scene.tileink.mode = "Path"
    scene.tileink.filter = "Off"
    scene.tileink.bounces = 1
    bpy.ops.object.camera_add(location=(0, 0, 4))
    scene.camera = bpy.context.object
    scene.camera.data.lens = scene.camera.data.sensor_width
    panel(-1, (1, 0, 0))
    panel(1, (0, 128/255, 0), principled=False)
    worker = tileink.Worker(backend)
    try:
        cache = tileink.SceneCache(worker.root)
        graph = bpy.context.evaluated_depsgraph_get()
        size = [128, 64]
        request = cache.export(graph, tileink.camera_for(graph.scene_eval, graph, size), size)
        assert not cache.warnings, cache.warnings
        assert len({o["material"]["emission_texture"] for o in request["objects"]}) == 2
        worker.start(request)
        pixels, info = worker.receive()
        assert info["material_rows"] == 2
        green = 4 * ((128/255 + 0.055)/1.055)**2.4
        patches = [pixels[24:40, x-6:x+6, :3].mean(axis=(0, 1)) for x in (16, 48, 80, 112)]
        np.testing.assert_allclose(patches, [[4,0,0], [0,0,0], [0,green,0], [0,0,0]], atol=.003)
        np.testing.assert_allclose(pixels[4:10, 12:20, :3], 0, atol=.003)
        np.testing.assert_allclose(pixels[-10:-4, 12:20, 0], 4, atol=.003)
        print(backend, patches)
        mat, tex, color = panel(3, (1, 1, 1))
        mat.node_tree.links.new(tex.outputs["Alpha"], color)
        fallback, _ = cache.material(bpy.context.object, mat, [])
        assert "emission_texture" not in fallback and cache.warnings
    finally:
        worker.close()


tileink.register()
try:
    check(sys.argv[sys.argv.index("--") + 1])
finally:
    tileink.unregister()
