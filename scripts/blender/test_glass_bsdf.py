"""Check the interface law emitted by a Blender Glass BSDF and Mix Shader."""
from pathlib import Path
import sys
from tempfile import TemporaryDirectory

import bpy

sys.path.insert(0, str(Path(__file__).resolve().parent))
from tileink import SceneCache


def check(cache):
    obj = bpy.context.object
    mat = bpy.data.materials.new("Glass")
    if not mat.node_tree:
        mat.use_nodes = True
    tree = mat.node_tree
    output = next(n for n in tree.nodes if n.type == "OUTPUT_MATERIAL")
    base = next(n for n in tree.nodes if n.type == "BSDF_PRINCIPLED")
    base.inputs["Transmission Weight"].default_value = 1.
    glass = tree.nodes.new("ShaderNodeBsdfGlass")
    glass.inputs["IOR"].default_value = 1.25

    def export(node):
        tree.links.new(node.outputs[0], output.inputs["Surface"])
        data, _ = cache.material(obj, mat, {})
        assert data["glass"]
        return data

    assert not export(base).get("glass_bsdf")
    assert "abbe_number" not in export(base)
    if "Transmission Dispersion Scale" in base.inputs:
        scale = base.inputs["Transmission Dispersion Scale"]
        number = base.inputs["Transmission Dispersion Abbe Number"]
        number.default_value = 32.
        scale.default_value = .5
        assert export(base)["abbe_number"] == 64.
        value = tree.nodes.new("ShaderNodeValue")
        value.outputs[0].default_value = 0.25
        link = tree.links.new(value.outputs[0], scale)
        assert export(base)["abbe_number"] == 128.
        tree.links.remove(link)
        assert "abbe_number" not in export(glass)
        scale.default_value = 0.
        assert "abbe_number" not in export(base)
    assert export(glass)["glass_bsdf"] and export(glass)["ior"] == 1.25
    mix = tree.nodes.new("ShaderNodeMixShader")
    tree.links.new(glass.outputs[0], mix.inputs[1])
    tree.links.new(base.outputs[0], mix.inputs[2])
    for weight, relative in [(0., True), (.5, False), (1., False)]:
        mix.inputs[0].default_value = weight
        assert export(mix).get("glass_bsdf", False) == relative
    tree.links.new(tree.nodes.new("ShaderNodeBsdfGlass").outputs[0], mix.inputs[2])
    mix.inputs[0].default_value = .5
    assert export(mix)["glass_bsdf"]


if __name__ == "__main__":
    with TemporaryDirectory() as tmp:
        check(SceneCache(Path(tmp)))
