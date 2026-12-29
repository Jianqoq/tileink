"""Run in Blender with --background --factory-startup --python-exit-code 12.

The fixtures cover opaque specular/gloss, a metallic mirror and thin glass.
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


def square_fixture(material):
    scene = bpy.context.scene
    for obj in list(scene.objects):
        bpy.data.objects.remove(obj, do_unlink=True)
    bpy.ops.object.camera_add(location=(0, 0, 2))
    scene.camera = bpy.context.object
    scene.camera.data.type = 'ORTHO'
    scene.camera.data.ortho_scale = 1
    bpy.ops.mesh.primitive_plane_add()
    bpy.context.object.data.materials.append(material)
    return scene


def render_square(scene, path, samples):
    scene.render.engine = 'CYCLES'
    scene.cycles.device = 'CPU'
    scene.cycles.samples = samples
    scene.cycles.use_denoising = False
    scene.render.threads_mode = 'FIXED'
    scene.render.threads = 1
    scene.render.resolution_x = scene.render.resolution_y = 8
    scene.render.resolution_percentage = 100
    scene.render.image_settings.file_format = 'OPEN_EXR'
    scene.render.image_settings.color_depth = '32'
    scene.render.filepath = str(path)
    bpy.ops.render.render(write_still=True)
    image = bpy.data.images.load(scene.render.filepath, check_existing=False)
    return tuple(image.pixels[:3])


def transmission_fixture(material):
    scene = square_fixture(material)
    scene.world.node_tree.nodes.get('Background').inputs['Strength'].default_value = 0.
    emitter = bpy.data.materials.new('Backlight')
    if emitter.node_tree is None:
        emitter.use_nodes = True
    nodes = emitter.node_tree.nodes
    output = next(n for n in nodes if n.type == 'OUTPUT_MATERIAL')
    glow = nodes.new('ShaderNodeEmission')
    glow.inputs['Color'].default_value = (.8, .3, .1, 1.)
    emitter.node_tree.links.new(glow.outputs[0], output.inputs['Surface'])
    bpy.ops.mesh.primitive_plane_add(location=(0, 0, -.25))
    bpy.context.object.data.materials.append(emitter)
    return scene


def render_color(material, conversion, directory):
    tree = material.node_tree
    surface = tree.nodes.new('ShaderNodeEmission')
    output = next(n for n in tree.nodes if n.type == 'OUTPUT_MATERIAL')
    tree.links.new(conversion.outputs['Base Color'], surface.inputs['Color'])
    tree.links.new(surface.outputs[0], output.inputs['Surface'])
    return render_square(square_fixture(material), directory / 'conversion.exr', 1)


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
        (library / 'mesh.sheet.material.json').write_text(json.dumps(dict(
            BaseOrDiffuseColor=[1., 1., 1.], Metalness=0., Roughness=0., IoR=1.5,
            ThinSurface=True, EnableTransmission=True, TransmissionFactor=1.)))
        # A scene override wins over the shared material.
        override = library / scene_file.stem
        override.mkdir()
        (override / 'mesh.post.material.json').write_text(json.dumps(dict(ref, Roughness=.12)))
        post, surface = tagged_material('Post')
        mirror, mirror_surface = tagged_material('Mirror')
        glass, glass_surface = tagged_material('Glass')
        sheet, sheet_surface = tagged_material('Sheet')
        materials = [post, mirror, glass, sheet]
        surface.inputs['Roughness'].default_value = .25
        glass_surface.inputs['Transmission Weight'].default_value = 1.
        # Reproduce a material with the transmission restored in isolation.
        sheet_surface.inputs['Metallic'].default_value = 1.
        sheet_surface.inputs['Transmission Weight'].default_value = 1.
        thin = sheet_surface.inputs.get('Thin Wall')
        if thin is not None:
            thin.default_value = True
            scene = transmission_fixture(sheet)
            blocked = render_square(scene, directory / 'metallic-sheet.exr', 64)
            assert max(blocked) < .01, blocked
        constants = 2 if thin is not None else 1
        assert apply_reference_materials(materials, scene_file) == (1, constants)
        assert apply_reference_materials(materials, scene_file) == (0, constants)
        if thin is not None:
            assert sheet_surface.inputs['Metallic'].default_value == 0.
            assert sheet_surface.inputs['Transmission Weight'].default_value == 1.
            assert thin.default_value
            passed = render_square(scene, directory / 'dielectric-sheet.exr', 64)
            assert passed[0] > .65 and passed[1] > .24 and passed[2] > .08, passed
            print("Thin glass transmission passed", blocked, passed)
        else:
            assert sheet_surface.inputs['Metallic'].default_value == 1.
            print("Thin glass render skipped because this Blender has no Thin Wall input")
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
