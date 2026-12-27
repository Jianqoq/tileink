"""Factory-scene regression test for evaluated .blend import without a GPU."""
import argparse
import json
from pathlib import Path
import sys
import tempfile

import bpy
import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parent))
from export_player import export
import tileink
from tileink.static_materials import _grid, baked_fields


def snapshot(folder, *, materials=True, edge=0):
    export(argparse.Namespace(
        folder=folder, max_texture_edge=edge, rtxpt_materials=None, open_sheets=False,
        max_bounces=6, rr=True, roulette=False, trace_percent=100, rtxpt_scene=None,
        render_graph=True, static_materials=materials, exposure=None, auto_exposure=None, tone_map="Aces",
    ))
    return json.loads((folder / "scene.json").read_text(encoding="utf-8"))


def test_fields(root):
    scene = bpy.context.scene
    mesh = bpy.data.meshes.new("Chart")
    points = [(x / 7, y / 3, 0.) for y in range(4) for x in range(8)]
    faces = [(i, i + 1, i + 9, i + 8) for i in range(23) if i % 8 != 7]
    mesh.from_pydata(points, [], faces)
    assert _grid(mesh)[:2] == (8, 4)
    hole = bpy.data.meshes.new("Hole")
    hole.from_pydata(points, [], faces[:2] + faces[3:])
    assert _grid(hole) is None
    bpy.data.meshes.remove(hole)
    obj = bpy.data.objects.new("Static surface", mesh)
    scene.collection.objects.link(obj)
    mat = bpy.data.materials.new("Position field")
    if not mat.node_tree:
        mat.use_nodes = True
    mesh.materials.append(mat)
    tree = mat.node_tree
    base = next(n for n in tree.nodes if n.type == "BSDF_PRINCIPLED").inputs["Base Color"]
    geom = tree.nodes.new("ShaderNodeNewGeometry")
    tree.links.new(geom.outputs["Position"], base)
    ids = [len(t) for t in (bpy.data.scenes, bpy.data.meshes, bpy.data.materials, bpy.data.images)]
    assert not snapshot(root / "unbaked", materials=False)["images"]
    folder = root / "chart"
    frame = snapshot(folder, edge=10)
    image, = frame["images"]
    assert image["size"] == [10, 8]
    rgb = np.fromfile(folder / f"{image['id']}.rgba", "u1").reshape(8, 10, 4)
    assert rgb[3, 3, 0] < rgb[3, 6, 0] and rgb[3, 5, 1] < rgb[4, 5, 1]
    assert rgb[:, :, 2].max() == 0
    item, = [entry for entry in frame["objects"] if entry["material"].get("texture") == 0]
    vertices = np.fromfile(folder / f"{item['geometry']}.bin", "<f4").reshape(-1, 8)
    np.testing.assert_allclose(vertices[:, 6:8], (2.5 + vertices[:, :2] * [5, 3]) / [10, 8],
                               atol=1e-6)
    assert not mesh.uv_layers and obj.data == mesh and base.links[0].from_node == geom
    try:
        with baked_fields(scene, 0, set()):
            assert obj.data != mesh
            raise ValueError("abort snapshot")
    except ValueError as error:
        assert str(error) == "abort snapshot"
    assert obj.data == mesh and ids == [len(t) for t in (bpy.data.scenes, bpy.data.meshes,
                                                        bpy.data.materials, bpy.data.images)]
    # A view-dependent material must never be baked from an auxiliary scene.
    tree.links.new(geom.outputs["Incoming"], base)
    with baked_fields(scene, 0, set()):
        assert obj.data == mesh
    mesh.uv_layers.new(name="Coordinates")
    texture = tree.nodes.new("ShaderNodeTexImage")
    texture.image = bpy.data.images.new("Swatch", 2, 2)
    tint = tree.nodes.new("ShaderNodeHueSaturation")
    tree.links.new(texture.outputs[0], tint.inputs["Color"])
    mix = tree.nodes.new("ShaderNodeMixRGB")
    mix.blend_type = "MULTIPLY"
    mix.inputs[0].default_value = 1
    tree.links.new(tint.outputs[0], mix.inputs[1])
    tree.links.new(geom.outputs["Position"], mix.inputs[2])
    tree.links.new(mix.outputs[0], base)
    assert len(snapshot(root / "tinted")["images"]) == 1
    other = tree.nodes.new("ShaderNodeTexImage")
    other.image = bpy.data.images.new("Second", 2, 2)
    tree.links.new(other.outputs[0], mix.inputs[2])
    assert not snapshot(root / "ambiguous")["images"]
    bpy.data.objects.remove(obj, do_unlink=True)
    bpy.data.meshes.remove(mesh)
    bpy.data.materials.remove(mat)


def test_snapshot(root):
    scene = bpy.context.scene
    cube = bpy.context.active_object
    array = cube.modifiers.new("Render only", "ARRAY")
    array.count = 3
    array.show_viewport = False
    array.show_render = True
    other = cube.copy()
    other.hide_render = True
    scene.collection.objects.link(other)
    world = scene.world.node_tree
    light = world.nodes.new("ShaderNodeLightPath")
    mix = world.nodes.new("ShaderNodeMix")
    mix.data_type = "RGBA"
    world.links.new(light.outputs["Is Camera Ray"], mix.inputs[0])
    colors = [s for s in mix.inputs if s.name in {"A", "B"} and s.enabled]
    colors[0].default_value = (.1, .2, .3, 1.)
    colors[1].default_value = (1., .9, .8, 1.)
    bg = world.nodes["Background"]
    bg.inputs["Strength"].default_value = 2.
    world.links.new(next(s for s in mix.outputs if s.enabled), bg.inputs["Color"])
    before = scene.render.engine, scene.render.use_compositing, scene.render.use_sequencer
    frame = snapshot(root / "full")
    assert frame["version"] == 2
    assert sum(o["material"]["count"] for o in frame["objects"]) == 3 * 12 * 3
    assert all(o.get("pose") is None for o in frame["objects"])
    np.testing.assert_allclose(frame["sky"], [.2, .4, .6])
    assert frame["filter"] == "RR_RTXPT_F"
    assert before == (scene.render.engine, scene.render.use_compositing, scene.render.use_sequencer)
    # Other Light Path outputs are not interchangeable with camera visibility.
    world.links.new(light.outputs["Is Shadow Ray"], mix.inputs[0])
    try:
        snapshot(root / "unsupported")
    except ValueError as err:
        assert "Expected Background" in str(err)
    else:
        raise AssertionError("unrelated world mixture was silently substituted")
    assert not (root / "unsupported" / "scene.json").exists()
    assert before == (scene.render.engine, scene.render.use_compositing, scene.render.use_sequencer)


tileink.register()
try:
    with tempfile.TemporaryDirectory() as temp:
        test_fields(Path(temp))
        test_snapshot(Path(temp))
finally:
    tileink.unregister()
print("Player render-graph import passed")
