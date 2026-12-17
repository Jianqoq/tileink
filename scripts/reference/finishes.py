"""Calibrated inputs for surface and absorbing-medium comparisons."""
import bpy
import numpy as np


def apply(materials, folder):
    textures = []

    def surface(name):
        tree = bpy.data.materials[name].node_tree
        return tree, tree.nodes.get('Principled BSDF')

    for name in ('Petrol enamel', 'Cinnabar'):
        _, shader = surface(name)
        shader.inputs['Coat Weight'].default_value = .32
        shader.inputs['Coat Roughness'].default_value = .12
        materials[name].update(coat=.32, coat_roughness=.12)
    for name in ('316 satin', 'Anodised gold'):
        _, shader = surface(name)
        shader.inputs['Anisotropic'].default_value = .6
        materials[name].update(anisotropy=.6)

    if 'Parchment' in materials:
        tree, shader = surface('Parchment')
        shader.inputs['Sheen Weight'].default_value = .18
        shader.inputs['Sheen Roughness'].default_value = .65
        materials['Parchment'].update(sheen=[.18]*3, sheen_roughness=.65)
        # Both samplers use the same sRGB texels, with V=0 in the first row.
        y, x = np.indices((128, 128))
        weave = np.where((x//4+y//4)%2, x%4, y%4)
        colors = np.array([[159,133,96],[201,173,128],[224,200,161],[209,181,129]], np.uint8)
        rgba = np.full((128,128,4),255,np.uint8)
        rgba[:,:,:3] = colors[weave]
        index = len(textures)
        textures.append([rgba.shape[1], rgba.shape[0]])
        rgba.tofile(folder/f'base-{index}.rgba')
        image = bpy.data.images.new('Weave',128,128,alpha=True)
        image.colorspace_settings.name='sRGB'
        image.pixels.foreach_set((rgba.astype('f')/255).ravel())
        image.update()
        image.pack()
        node = tree.nodes.new('ShaderNodeTexImage')
        node.image = image
        node.interpolation = 'Linear'
        tree.links.new(node.outputs['Color'],shader.inputs['Base Color'])
        materials['Parchment'].update(texture=index,color=[1,1,1])

    tree, shader = surface('Optical glass')
    absorption = tree.nodes.new('ShaderNodeVolumeAbsorption')
    color = np.array([.18,.84,.93])
    density = 14.
    absorption.inputs['Color'].default_value = (*color,1.)
    absorption.inputs['Density'].default_value = density
    output = tree.nodes.get('Material Output')
    tree.links.new(absorption.outputs['Volume'], output.inputs['Volume'])
    materials['Optical glass'].update(attenuation=np.exp(color-1).tolist(), distance=1/density)
    return textures
