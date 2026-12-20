"""Scanned old bark and fine juvenile tissue, in independent materials."""

from pathlib import Path
import numpy as np
import bpy
from sculpt import BARK
from surfaces import surface, texture, noise


def read_maps(kind, folder):
    stem = BARK[kind][0]

    def load(suffix, linear):
        path = (Path(folder) / (stem + suffix)).resolve()
        if not path.is_file():
            raise FileNotFoundError(f"Run this study with its maps folder. Missing {path}")
        im = bpy.data.images.load(str(path), check_existing=True)
        if linear:
            im.colorspace_settings.name = "Non-Color"
        return im

    field = load("_disp_2k.exr", True)
    w, h = field.size
    pix = np.empty((h, w, 4), "f")
    field.pixels.foreach_get(pix.ravel())
    relief = pix[:, :, 0].copy()
    bpy.data.images.remove(field)
    maps = [load("_diff_4k.jpg", False), load("_nor_gl_4k.jpg", True), load("_rough_2k.jpg", True)]
    for im in maps:
        if not im.packed_file:
            im.pack()
    return relief, maps


def bark_shader(kind, maps):
    mat, base = surface(kind + "   /   mature bark", (0.111, 0.077, 0.066), 0.78)
    tree = mat.node_tree
    for idx, im in enumerate(maps):
        tex = tree.nodes.new("ShaderNodeTexImage")
        tex.image = im
        tex.location = (-768, 375 - idx * 382)
        slot = ("Base Color", "Normal", "Roughness")[idx]
        if idx == 1:
            n = tree.nodes.new("ShaderNodeNormalMap")
            n.location = (-438, 5)
            n.inputs["Strength"].default_value = 0.86
            tree.links.new(tex.outputs["Color"], n.inputs["Color"])
            tree.links.new(n.outputs[0], base.inputs["Normal"])
        else:
            tree.links.new(tex.outputs["Color"], base.inputs[slot])
    return mat


def shoot_shader(kind, young):
    """A continuous fine epidermis, with small transverse scars and lenticels."""
    name = kind + ("   /   buds and twigs" if young else "   /   lateral wood")
    tint = {
        "Pine": ([117, 83, 59], [98, 69, 48]),
        "Oak": ([96, 86, 64], [97, 78, 42]),
        "Willow": ([84, 78, 63], [111, 93, 38]),
    }[kind][young]
    rnd = np.random.default_rng(181 + int(young))
    v, u = np.indices((1536, 768), dtype="f")
    u = (u + 0.5) / 768
    v = (v + 0.5) / 1536

    def n(w, h):
        return noise(u, v, w, h, rnd)

    a = n(6, 13)
    b = n(20, 24)
    c = n(99, 41)
    d = n(165, 342)
    e = n(26, 205)
    grit = n(351, 544)
    flecks = np.clip((e + 0.22 * d + 0.19 * b + 0.151 * grit - 0.77) * 4.0, 0, 1)
    dark = np.clip((c + 0.23 * grit + 0.8 * a - 0.75) * 3.0, 0, 1)
    band = np.clip((n(5, 32) + 0.18 * a + 0.17 * d + 0.18 * b - 0.12) * 1.97, 0, 1)
    color = (0.94 + 0.23 * a + 0.12 * b + 0.064 * c + 0.11 * d + 0.093 * grit - 0.14 * dark + 0.085 * band)[
        ..., None
    ] * np.array(tint, "f")
    if kind == "Pine" and not young:
        color += np.array([-13.0, -2.0, 4.0], "f") * band[..., None]
    # Narrow longitudinal cracks between older plates. Form them in a
    # periodic domain, so their colour and relief wrap around the stem.
    cracks = n(37 if young else 65, 11)
    split = np.exp(-np.square((cracks + 0.165 * c + 0.149 * e + 0.056 * d) * 14.0))
    split *= np.clip(2.16 * (n(14, 29) + 0.23) + 0.18 * b, 0.0, 1.0)
    color *= 1.0 - (0.18 if young else 0.49) * split[..., None]
    color += flecks[..., None] * np.array([59, 55, 42], "f")
    mat, base = surface(name, tuple((np.array(tint) / 255.0) ** 2.2), 0.74)
    tree = mat.node_tree
    albedo = tree.nodes.new("ShaderNodeTexImage")
    albedo.location = (-668, 362)
    albedo.image = texture(name, np.clip(color / 255.0, 0.01, 0.98), False)
    tree.links.new(albedo.outputs[0], base.inputs["Base Color"])
    height = tree.nodes.new("ShaderNodeTexImage")
    height.location = (-669, -127)
    h = 0.51 + 0.116 * b + 0.125 * c + 0.067 * d + 0.091 * grit + 0.21 * flecks - 0.32 * split
    height.image = texture(name + "  /  lenticels", np.clip(h, 0.0, 1.0), True)
    bump = tree.nodes.new("ShaderNodeBump")
    bump.location = (-326, -108)
    bump.inputs["Distance"].default_value = 0.00024 if young else 0.00138
    bump.inputs["Strength"].default_value = 0.79
    tree.links.new(height.outputs[0], bump.inputs["Height"])
    tree.links.new(bump.outputs[0], base.inputs["Normal"])
    return mat


def unite(mat, kind):
    """Continuous rest-space projection on the collars, with physical relief."""
    tree = mat.node_tree
    base = tree.nodes.get("Principled BSDF")

    def add(cls, x, y, tag):
        n = tree.nodes.new(cls)
        n.location = (x * 216, y * 195)
        n.label = tag
        return n

    def attr(name, x, y):
        n = add("ShaderNodeAttribute", x, y, name)
        n.attribute_name = name
        return n

    def sep(source, x, y):
        n = add("ShaderNodeSeparateXYZ", x, y, "Components")
        tree.links.new(source, n.inputs[0])
        return n.outputs

    def mix(f, a, b, x, y, title):
        n = add("ShaderNodeMixRGB", x, y, title)
        tree.links.new(f, n.inputs[0])
        tree.links.new(a, n.inputs[1])
        tree.links.new(b, n.inputs[2])
        return n.outputs[0]

    strength = attr("collar", -6, -6).outputs["Fac"]
    weights = sep(attr("wood_planes", -15, 0).outputs["Vector"], -14, 0)
    xyz = sep(attr("wood_rest", -15, -3).outputs["Vector"], -14, -3)
    width, height = BARK[kind][1:3]
    col = base.inputs["Base Color"].links[0].from_socket
    rough = base.inputs["Roughness"].links[0].from_socket
    unit_normal = base.inputs["Normal"].links[0].from_socket
    for source, index in [(col, 0), (rough, 1)]:
        layer = None
        for j, (u, v) in enumerate([(1, 2), (0, 2), (0, 1)]):
            y = 6 - 2.7 * j - index * 9.6
            proj = add("ShaderNodeCombineXYZ", -13, y, "Rest plane")
            tree.links.new(xyz[u], proj.inputs[0])
            tree.links.new(xyz[v], proj.inputs[1])
            scale = add("ShaderNodeVectorMath", -12, y, "Physical scale")
            scale.operation = "MULTIPLY"
            scale.inputs[1].default_value = (1.0 / width, 1.0 / height, 1.0)
            tree.links.new(proj.outputs[0], scale.inputs[0])
            tex = add("ShaderNodeTexImage", -11, y, "Common wood")
            tex.image = source.node.image
            tree.links.new(scale.outputs[0], tex.inputs[0])
            val = add("ShaderNodeVectorMath", -9.4, y, "Plane weight")
            val.operation = "SCALE"
            tree.links.new(tex.outputs[0], val.inputs[0])
            tree.links.new(weights[j], val.inputs[3])
            if layer is None:
                layer = val.outputs[0]
            else:
                n = add("ShaderNodeVectorMath", -9 + j, y + 1.6, "Shared tissue")
                n.operation = "ADD"
                tree.links.new(val.outputs[0], n.inputs[0])
                tree.links.new(layer, n.inputs[1])
                layer = n.outputs[0]
        if index == 0:
            mixed = mix(strength, col, layer, -2.12, 3.2, "Bark and collar")
            if kind == "Pine":
                # Colour changes through the original bark, including its
                # ridges, instead of switching to a smooth branch at a seam.
                copper = attr("copper", -2, 5.5)
                tone = add("ShaderNodeMixRGB", -0.82, 4.7, "Maturing scales")
                tone.blend_type = "MULTIPLY"
                tone.inputs[2].default_value = (1.77, 0.91, 0.59, 1.0)
                tree.links.new(copper.outputs["Fac"], tone.inputs[0])
                tree.links.new(mixed, tone.inputs[1])
                mixed = tone.outputs[0]
            tree.links.new(mixed, base.inputs["Base Color"])
            # Coarse grooves are already displaced into the surface. Supply a
            # fine, directionally consistent bump only within the common tissue.
            micro = add("ShaderNodeBump", -5.35, 4.16, "Fibre relief")
            micro.inputs["Distance"].default_value = 0.0031
            micro.inputs["Strength"].default_value = 0.66
            tree.links.new(layer, micro.inputs["Height"])
            vect = mix(strength, unit_normal, micro.outputs["Normal"], -2.1, -0.79, "Bark orientation")
            normal = add("ShaderNodeVectorMath", -1.05, -0.93, "Unit surface normal")
            normal.operation = "NORMALIZE"
            tree.links.new(vect, normal.inputs[0])
            tree.links.new(normal.outputs[0], base.inputs["Normal"])
        else:
            tree.links.new(
                mix(strength, rough, layer, -2.13, -3.32, "Surface texture"), base.inputs["Roughness"]
            )
    # The native Tileink bridge reads a direct image on a standard surface.
    # Keep that fallback independent of the full Cycles shading graph.
    standard = tree.nodes.get("Material Output")
    standard.label = "Portable  /  UV bark"
    standard.location = (260, -1350)
    standard.target = "ALL"
    basic = add("ShaderNodeBsdfPrincipled", 0, -7, "Portable  /  albedo")
    basic.inputs["Roughness"].default_value = 0.78
    tree.links.new(col, basic.inputs["Base Color"])
    tree.links.new(basic.outputs[0], standard.inputs[0])
    full = tree.nodes.new("ShaderNodeOutputMaterial")
    full.target = "CYCLES"
    full.label = "Cycles  /  continuous bark"
    full.location = (290, 312)
    tree.links.new(base.outputs[0], full.inputs[0])
    viewport = tree.nodes.new("ShaderNodeOutputMaterial")
    viewport.target = "EEVEE"
    viewport.location = (290, -40)
    viewport.label = "Eevee  /  continuous bark"
    tree.links.new(base.outputs[0], viewport.inputs[0])
    viewport.is_active_output = True
    full.is_active_output = True
    standard.is_active_output = True
    assert tree.get_output_node("EEVEE") == viewport
    assert tree.get_output_node("CYCLES") == full and tree.get_output_node("ALL") == standard
    return mat


def cut_surface(kind):
    """Broken, oxidised hardwood. Growth rings run across the exposed end."""
    mat, b = surface(kind + "  /  exposed wood", (0.133, 0.073, 0.041), 0.93)
    rng = np.random.default_rng(632)
    y, x = (np.indices((768, 768), dtype="f") + 0.5) / 768.0

    def grain(nx, ny):
        return noise(x, y, nx, ny, rng)

    a = grain(7, 7)
    burls = grain(25, 21)
    fleck = grain(198, 132)
    h = x - 0.476
    k = y - 0.531
    r = np.hypot(h, k) + 0.014 * a + 0.005 * burls + 0.0017 * fleck
    theta = np.arctan2(k, h)
    years = 0.5 + 0.5 * np.sin(2 * np.pi * (r * 48.0 + 0.26 * np.cos(r * 67.0) + 0.2 * a))
    line = years**6
    angles = theta + 0.05 * burls + 0.014 * fleck + 0.022 * np.sin(24 * r)
    cracks = np.zeros_like(x)
    for i in range(9):
        var = rng.uniform(-np.pi, np.pi)
        width = rng.uniform(0.0012, 0.0043)
        f = np.exp(-np.square(np.sin((angles - var) / 2.0) * r / width))
        cracks = np.maximum(cracks, f * np.clip((r - rng.uniform(0.03, 0.30)) / 0.067, 0, 1))
    fibres = grain(282, 43)
    exposure = 0.74 + 0.19 * a + 0.089 * burls + 0.123 * fleck + 0.129 * fibres - 0.38 * line
    exposure *= 1.0 - 0.92 * cracks
    tint = {"Oak": [147.0, 116.0, 79.0], "Pine": [171.0, 128.0, 84.0], "Willow": [117.0, 95.0, 65.0]}[kind]
    color = exposure[..., None] * np.array(tint)
    edge = np.clip((r - 0.239) * 8.6, 0, 1)
    color += edge[..., None] * np.array([-14, -4, 3.0])
    nt = mat.node_tree
    for i, img in enumerate(
        [np.clip(color / 255.0, 0.011, 0.95), np.clip(0.65 * exposure + 0.19 - 0.42 * cracks, 0.0, 1.0)]
    ):
        node = nt.nodes.new("ShaderNodeTexImage")
        node.location = (-828, 417 - i * 476)
        node.image = texture(kind + "   /   weathered " + ("fibres" if i else "rings"), img, i == 1)
        if i:
            node2 = nt.nodes.new("ShaderNodeBump")
            node2.inputs["Distance"].default_value = 0.004
            node2.inputs["Strength"].default_value = 0.62
            node2.location = (-445, -126)
            nt.links.new(node.outputs[0], node2.inputs["Height"])
            nt.links.new(node2.outputs[0], b.inputs["Normal"])
        else:
            nt.links.new(node.outputs[0], b.inputs["Base Color"])
    return mat
