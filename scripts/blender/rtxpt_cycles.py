"""Restore RTXPT surface properties for in-memory Cycles references.

Run in Blender after importing a tagged scene, before capturing new references.
Never bake the conversion into an 8-bit texture or mutate the original .blend.
See docs/native/research-credits.md D28, D42 and D45.
"""
import json
import math
from pathlib import Path
import sys

import bpy

sys.path.insert(0, str(Path(__file__).resolve().parent))
from rtxpt_materials import material_library


def _conversion_group():
    """Express Tileink's filtered specular/gloss conversion in Blender nodes."""
    tree = bpy.data.node_groups.new("Tileink · Specular to metallic", "ShaderNodeTree")
    for name in ("Diffuse", "Reflectance"):
        tree.interface.new_socket(name=name, in_out='INPUT', socket_type='NodeSocketColor')
    tree.interface.new_socket(name="Base Color", in_out='OUTPUT', socket_type='NodeSocketColor')
    tree.interface.new_socket(name="Metallic", in_out='OUTPUT', socket_type='NodeSocketFloat')
    source = tree.nodes.new("NodeGroupInput")
    source.location = (-220, 0)
    levels = {}

    def node(kind, *args):
        n = tree.nodes.new(kind)
        links = []
        for i, item in enumerate(args):
            if isinstance(item, bpy.types.NodeSocket):
                tree.links.new(item, n.inputs[i])
                links.append(item.node.location.x)
            elif item is not None:
                n.inputs[i].default_value = item
        x = max(links, default=-220) + 220
        n.location = (x, levels.get(x, 0))
        levels[x] = n.location.y - 240
        return n

    def scalar(op, *args):
        n = node("ShaderNodeMath", *args)
        n.operation = op
        return n.outputs[0]

    def vector(op, *args):
        n = node("ShaderNodeVectorMath", *args)
        n.operation = op
        return n.outputs['Value' if op == 'DOT_PRODUCT' else 'Vector']

    def scaled(rgb, value):
        return vector('SCALE', rgb, None, None, value)

    def energy(rgb):
        square = vector('MULTIPLY', rgb, rgb)
        return scalar('SQRT', vector('DOT_PRODUCT', square, (.299, .587, .114)))

    diffuse, reflection = source.outputs[0], source.outputs[1]
    channels = node('ShaderNodeSeparateXYZ', reflection).outputs
    peak = scalar('MAXIMUM', channels[0], scalar('MAXIMUM', channels[1], channels[2]))
    diffuse = scaled(diffuse, scalar('DIVIDE', scalar('SUBTRACT', 1., peak), .96))
    # Positive root for the conductor fraction with dielectric F0 = 0.04.
    f = energy(reflection)
    b = scalar('DIVIDE', scalar('ADD', f, energy(diffuse)), .08)
    h = scalar('SUBTRACT', 1., b)
    c = scalar('MULTIPLY_ADD', f, 25., -1.)
    root = scalar('SQRT', scalar('MAXIMUM', 0., scalar('MULTIPLY_ADD', h, h, c)))
    metal = scalar('MULTIPLY', scalar('ADD', h, root), scalar('GREATER_THAN', c, 0.))
    metal.node.use_clamp = True
    # Combine the two color estimates after cancelling the potentially
    # singular 1/m and 1/(1-m) factors against their blending weights.
    base = scaled(diffuse, scalar('ADD', 1., metal))
    mm = scalar('MULTIPLY', metal, metal)
    reflected = scaled(reflection, mm)
    correction = scalar('MULTIPLY', .04, scalar('SUBTRACT', metal, mm))
    color = vector('SUBTRACT', vector('ADD', base, reflected), correction)
    color = vector('MINIMUM', vector('MAXIMUM', color, (0.,) * 3), (1.,) * 3)
    node('NodeGroupOutput', color, metal)
    return tree


def _texture(root, info, key, images):
    if not info.get(key) or not info.get('Enable' + key, True):
        return None
    path = (root / info[key]['path'].replace('\\', '/')).resolve()
    if not path.is_relative_to(root) or not path.is_file():
        raise ValueError(f"Missing or out-of-library texture: {path}")
    if path not in images:
        # Neither the diffuse alpha nor gloss is premultiplied. Do not
        # change the alpha mode or colorspace of a user's existing image.
        image = bpy.data.images.load(str(path), check_existing=False)
        if not all(image.size):
            raise ValueError(f"Could not decode {path}")
        image.colorspace_settings.name = 'sRGB'
        image.alpha_mode = 'CHANNEL_PACKED'
        images[path] = image
    return images[path]


def _apply(tree, surface, group, desc, base, specular):
    x, y = surface.location
    inputs = surface.inputs
    conversion = tree.nodes.new('ShaderNodeGroup')
    conversion.node_tree = group
    conversion.location = (x - 240, y)
    conversion['tileink_spec_gloss'] = True
    for i, (image, field) in enumerate(((base, 'BaseOrDiffuseColor'), (specular, 'SpecularColor'))):
        factor = desc[field]
        dest = conversion.inputs[i]
        if image is None:
            dest.default_value = (*factor, 1.)
            continue
        tex = tree.nodes.new('ShaderNodeTexImage')
        tex.image = image
        tex.location = (x - 910, y - 330 * i)
        src = tex.outputs['Color']
        if min(factor) < 1.:
            mul = tree.nodes.new('ShaderNodeVectorMath')
            mul.operation = 'MULTIPLY'
            mul.location = (x - 520, y - 330 * i)
            tree.links.new(src, mul.inputs[0])
            mul.inputs[1].default_value = factor
            src = mul.outputs[0]
        tree.links.new(src, dest)
        if i == 1:
            alpha = tree.nodes.new('ShaderNodeMath')
            alpha.operation = 'MULTIPLY_ADD'
            alpha.location = (x - 240, y - 290)
            tree.links.new(tex.outputs['Alpha'], alpha.inputs[0])
            alpha.inputs[1].default_value = desc['Roughness'] - 1.
            alpha.inputs[2].default_value = 1.
            tree.links.new(alpha.outputs[0], inputs['Roughness'])
    if specular is None:
        for link in list(inputs['Roughness'].links):
            tree.links.remove(link)
        inputs['Roughness'].default_value = desc['Roughness']
    for key in ('Base Color', 'Metallic'):
        tree.links.new(conversion.outputs[key], inputs[key])
    inputs['IOR'].default_value = desc.get('IoR', 1.5)
    inputs['Specular IOR Level'].default_value = .5


def apply_reference_materials(materials, scene_file):
    """Restore tagged opaque materials and constant, thin dielectric sheets."""
    scene_file = Path(scene_file).resolve()
    files = material_library(scene_file)
    images, changes, constants = {}, [], []
    for material in materials:
        model = material.get('RTXPTModel')
        if not model or not material.node_tree:
            continue
        name = material.get('RTXPTMaterial', material.name)
        path = files.get(f"{model}.{name}".casefold())
        if not path:
            continue
        desc = json.loads(path.read_text(encoding='utf-8-sig'))
        if desc.get('SkipRender'):
            continue
        tree = material.node_tree
        if any(n.get('tileink_spec_gloss') for n in tree.nodes):
            continue
        shaders = [n for n in tree.nodes if n.type == 'BSDF_PRINCIPLED']
        if len(shaders) != 1:
            continue
        inputs = shaders[0].inputs
        if any(inputs[k].is_linked for k in ('Transmission Weight', 'IOR', 'Specular IOR Level')):
            continue

        sg = desc.get('UseSpecularGlossModel', False)
        transmission = desc.get('TransmissionFactor', 0.) if desc.get('EnableTransmission', True) else 0.
        if not 0. <= transmission <= 1.:
            raise ValueError(f"Invalid transmission in {path}")
        texture_keys = ('BaseTexture', 'OcclusionRoughnessMetallicTexture')
        if transmission:
            thin = inputs.get('Thin Wall')
            if (sg or not desc.get('ThinSurface') or desc.get('Metalness', 0.) != 0.
                    or thin is None or thin.is_linked):
                continue
            texture_keys += ('TransmissionTexture',)
        elif inputs['Transmission Weight'].default_value:
            continue
        if not sg and any(desc.get(k) and desc.get('Enable' + k, True) for k in texture_keys):
            continue
        for key in (('BaseOrDiffuseColor', 'SpecularColor') if sg else ('BaseOrDiffuseColor',)):
            if len(desc[key]) != 3 or not all(0 <= x <= 1 for x in desc[key]):
                raise ValueError(f"Invalid {key} in {path}")
        ior = desc.get('IoR', 1.5)
        if not 0 <= desc['Roughness'] <= 1 or not (math.isfinite(ior) and 1 <= ior <= 1000):
            raise ValueError(f"Invalid optical properties in {path}")
        if not sg:
            if not 0 <= desc.get('Metalness', 0.) <= 1.:
                raise ValueError(f"Invalid metalness in {path}")
            if not any(inputs[k].is_linked for k in ('Base Color', 'Roughness', 'Metallic')):
                constants.append((inputs, desc, transmission))
            continue
        textures = [_texture(scene_file.parent, desc, key, images)
                    for key in ('BaseTexture', 'OcclusionRoughnessMetallicTexture')]
        changes.append((tree, shaders[0], desc, textures))
    if changes:
        group = _conversion_group()
        for tree, shader, desc, textures in changes:
            _apply(tree, shader, group, desc, *textures)
    for inputs, desc, transmission in constants:
        inputs['Base Color'].default_value = (*desc['BaseOrDiffuseColor'], 1.)
        inputs['Roughness'].default_value = desc['Roughness']
        inputs['Metallic'].default_value = desc.get('Metalness', 0.)
        inputs['IOR'].default_value = desc.get('IoR', 1.5)
        inputs['Specular IOR Level'].default_value = .5
        if transmission:
            # Principled and KHR_materials_transmission suppress transmission
            # at full metallic (research-credits.md, D45). Restore both
            # channels from the same source, including the sheet flag.
            inputs['Transmission Weight'].default_value = transmission
            inputs['Thin Wall'].default_value = True
    return len(changes), len(constants)


if __name__ == '__main__':
    args = sys.argv[sys.argv.index('--') + 1:]
    if len(args) != 1:
        raise SystemExit("Expected -- path/to/asset.scene.json")
    print("Restored specular/gloss and constant metallic/roughness:",
          apply_reference_materials(bpy.data.materials, args[0]))
