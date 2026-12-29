"""Run in Blender with --background --factory-startup --python-exit-code 12.

The fixtures model an opaque specular/gloss asset and a metallic mirror.
"""
import json
import math
from pathlib import Path
import sys
import tempfile

import bpy

sys.path.insert(0, str(Path(__file__).resolve().parent))
from rtxpt_cycles import apply_reference_materials


def tagged_material(name):
    material = bpy.data.materials.new(name)
    material['RTXPTModel'] = 'Mesh'
    material['RTXPTMaterial'] = name
    if material.node_tree is None:
        material.use_nodes = True
    surface = next(n for n in material.node_tree.nodes if n.type == 'BSDF_PRINCIPLED')
    return material, surface


def render_color(material, conversion, directory):
    tree = material.node_tree
    surface = tree.nodes.new('ShaderNodeEmission')
    output = next(n for n in tree.nodes if n.type == 'OUTPUT_MATERIAL')
    tree.links.new(conversion.outputs['Base Color'], surface.inputs['Color'])
    tree.links.new(surface.outputs[0], output.inputs['Surface'])
    scene = bpy.context.scene
    for obj in list(scene.objects):
        bpy.data.objects.remove(obj, do_unlink=True)
    bpy.ops.object.camera_add(location=(0, 0, 2))
    scene.camera = bpy.context.object
    scene.camera.data.type = 'ORTHO'
    scene.camera.data.ortho_scale = 1
    bpy.ops.mesh.primitive_plane_add()
    bpy.context.object.data.materials.append(material)
    scene.render.engine = 'CYCLES'
    scene.cycles.device = 'CPU'
    scene.cycles.samples = 1
    scene.cycles.use_denoising = False
    scene.render.threads_mode = 'FIXED'
    scene.render.threads = 1
    scene.render.resolution_x = scene.render.resolution_y = 8
    scene.render.resolution_percentage = 100
    scene.render.image_settings.file_format = 'OPEN_EXR'
    scene.render.image_settings.color_depth = '32'
    scene.render.filepath = str(directory / 'conversion.exr')
    bpy.ops.render.render(write_still=True)
    image = bpy.data.images.load(scene.render.filepath, check_existing=False)
    return tuple(image.pixels[:3])


def main():
    # Cycles interprets braces in the output path as template variables.
    # Use the repository's build artifacts directory rather than a redirected
    # profile TEMP path, which can contain braces on Windows.
    output_root = Path(__file__).resolve().parents[2] / "target"
    output_root.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="cycles-material-test-", dir=output_root) as temp:
        directory = Path(temp)
        library = directory / 'Materials'
        library.mkdir()
        scene_file = directory / 'test.scene.json'
        ref = dict(BaseOrDiffuseColor=[.018, .017, .019], SpecularColor=[.50, .51, .48],
                   UseSpecularGlossModel=True, Roughness=.077, IoR=1.5)
        (library / 'mesh.post.material.json').write_text(json.dumps(ref))
        (library / 'mesh.mirror.material.json').write_text(json.dumps(dict(
            BaseOrDiffuseColor=[.6, .6, .9], Metalness=1., Roughness=0., IoR=1.5)))
        (library / 'mesh.glass.material.json').write_text(json.dumps(dict(
            ref, EnableTransmission=True, TransmissionFactor=1.)))
        # A scene override wins over the shared material.
        override = library / scene_file.stem
        override.mkdir()
        (override / 'mesh.post.material.json').write_text(json.dumps(dict(ref, Roughness=.12)))
        post, surface = tagged_material('Post')
        mirror, mirror_surface = tagged_material('Mirror')
        glass, glass_surface = tagged_material('Glass')
        materials = [post, mirror, glass]
        surface.inputs['Roughness'].default_value = .25
        glass_surface.inputs['Transmission Weight'].default_value = 1.
        assert apply_reference_materials(materials, scene_file) == (1, 1)
        assert apply_reference_materials(materials, scene_file) == (0, 1)
        conversion = surface.inputs['Base Color'].links[0].from_node
        assert surface.inputs['Metallic'].links[0].from_node == conversion
        assert math.isclose(surface.inputs['Roughness'].default_value, .12, abs_tol=1e-6)
        assert math.isclose(mirror_surface.inputs['Base Color'].default_value[2], .9, abs_tol=1e-6)
        assert mirror_surface.inputs['Metallic'].default_value == 1.
        assert glass_surface.inputs['Transmission Weight'].default_value == 1.
        assert not glass_surface.inputs['Base Color'].is_linked

        # Inspect the linear diffuse/specular workflow output, without BSDF
        # sampling noise. The old dielectric material's base was below 0.02.
        rgb = render_color(post, conversion, directory)
        assert all(.43 < x < .53 for x in rgb) and rgb[1] > rgb[0] > rgb[2], rgb
        print("Specular/gloss and constant metallic reference conversion passed", rgb)


main()
