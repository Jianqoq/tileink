"""Generate portable bark and pigment textures as part of the Blender scene."""

import numpy as np
import bpy


def noise(u, v, x, y, rng):
    """Periodic cubic value noise, including the bark's wrapped UV seam."""
    table = rng.uniform(-1.0, 1.0, (y, x)).astype("f")
    a = (u * x) % x
    b = (v * y) % y
    i = a.astype("i")
    j = b.astype("i")
    a -= i
    b -= j
    a = a * a * (3 - 2 * a)
    b = b * b * (3 - 2 * b)
    i %= x
    j %= y
    i1 = (i + 1) % x
    j1 = (j + 1) % y
    left = (1 - b) * table[j, i] + b * table[j1, i]
    right = (1 - b) * table[j, i1] + b * table[j1, i1]
    return (1 - a) * left + a * right


def pigment(kind, n):
    rng = np.random.default_rng({"Oak": 4992, "Willow": 2918, "Pine": 3780}[kind])
    w, h = n // 4, n // 3
    y, x = np.indices((h, w), dtype="f") + 0.5
    x = (x / w - 0.5) / 0.48
    y = (y / h - 0.016) / 0.968
    base = {"Oak": (82, 123, 42), "Willow": (125, 150, 68), "Pine": (57, 103, 48)}[kind]
    rgb = np.empty((3 * h, 4 * w, 3), "f")
    bump = np.empty((3 * h, 4 * w), "f")
    for k in range(12):
        v = y
        u = x
        ax = abs(u)
        length = np.clip(v, 0.0, 1.0)
        tip = 1 - length
        rnd = rng.normal(0, 1, x.shape).astype("f")

        def pattern(freq):
            return noise(u, v, freq, freq * 3, rng)

        mottling = 0.54 * pattern(3) + 0.28 * pattern(8) + 0.16 * pattern(20) + 0.11 * pattern(81)
        main = np.exp(-np.square(u / (0.009 + 0.046 * tip)))
        height = v - 0.11 * ax - 0.022 * ax**2 + np.sign(u) * 0.024
        repeats = (8 + (0.6 if k % 2 else -0.48)) * height + 0.025 * mottling
        side = np.exp(-np.square((np.mod(repeats + 0.5, 1) - 0.5) / (0.012 + 0.015 * (1 - ax)))) * (
            1 - ax * 0.6
        )
        veins = np.exp(-np.square(np.sin(repeats * 23.0 + 4.5 * ax + 1.44 * mottling) * 5.5))
        lines = 0.87 * main + side * 0.68 + veins * 0.22
        fold = 0.031 * np.sin(repeats * 6.283)
        if kind == "Pine":
            lines = 0.17 * main + 0.083 * np.cos(11 * x)
            fold = 0.08 * np.sin(8 * x)
        color = np.asarray(base, "f") + np.asarray([24, 14, 3], "f") * np.clip(
            rng.normal(0, 0.87), -1.06, 1.5
        )
        if k in (3, 8):
            color += np.array([26.0, 23.0, 3.0])
        value = 0.79 + 0.23 * length + 0.19 * mottling + 0.046 * rnd + 0.036 * ax + fold
        blade = color * value[..., None] + lines[..., None] * np.asarray([65.0, 61.0, 16.0], "f")
        rim = np.clip((ax - 0.918 + 0.085 * mottling) * 13, 0.0, 1.0)
        blade += rim[..., None] * np.asarray([19.0, 9.0, -3.0], "f")
        speck = np.clip((mottling + 0.16 * pattern(40) - 0.58) * 7, 0, 1)
        blade += speck[..., None] * np.asarray([8.0, -27.0, -17.0], "f")
        if kind != "Pine":
            blade[v < 0.105] = np.asarray([108, 112, 41], "f") * value[v < 0.105, None]
        cut = np.s_[h * (k // 4) : h * (k // 4 + 1), w * (k % 4) : w * (k % 4 + 1)]
        rgb[cut] = blade / 255
        bump[cut] = 0.26 + 0.53 * lines + fold * 2.2 + 0.13 * mottling + 0.014 * rnd
    return np.clip(rgb, 0.009, 0.92), np.clip(bump, 0.0, 1.0)


def texture(name, pixels, linear):
    h, w = pixels.shape[:2]
    image = bpy.data.images.new(name, width=w, height=h, alpha=False)
    image.colorspace_settings.name = "Non-Color" if linear else "sRGB"
    data = np.ones((h, w, 4), "f")
    data[:, :, :3] = pixels if pixels.ndim == 3 else pixels[:, :, None]
    image.pixels.foreach_set(data.ravel())
    image.update()
    image.pack()
    return image


def surface(name, color, rough):
    m = bpy.data.materials.new(name=name)
    if not m.node_tree:
        m.use_nodes = True
    m.diffuse_color = (*color, 1.0)
    tree = m.node_tree
    bsdf = tree.nodes.get("Principled BSDF")
    bsdf.inputs["Base Color"].default_value = (*color, 1.0)
    bsdf.inputs["Roughness"].default_value = rough
    return m, bsdf


def leaves(kind, quality):
    title = kind + "   /   blades"
    mat, bsdf = surface(title, (0.08, 0.22, 0.035), 0.48)
    tree = mat.node_tree
    bsdf.inputs["Specular IOR Level"].default_value = 0.29
    bsdf.inputs["Thin Wall"].default_value = True
    bsdf.inputs["Subsurface Weight"].default_value = 0.24 if kind != "Pine" else 0.12
    bsdf.inputs["Subsurface Scale"].default_value = 0.001
    color, relief = pigment(kind, 1536 if quality else 384)
    # A direct albedo image is understood by both Cycles and Tileink.
    for idx, tex in enumerate((color, relief)):
        node = tree.nodes.new("ShaderNodeTexImage")
        node.image = texture(title + ("   /   relief" if idx else "   /   pigment"), tex, idx == 1)
        node.location = (-884, 365 - idx * 407)
        node.interpolation = "Linear"
        if idx:
            bump = tree.nodes.new("ShaderNodeBump")
            bump.location = (-496, -90)
            bump.inputs["Strength"].default_value = 0.37
            bump.inputs["Distance"].default_value = 0.00019
            tree.links.new(node.outputs["Color"], bump.inputs["Height"])
            tree.links.new(bump.outputs["Normal"], bsdf.inputs["Normal"])
        else:
            tree.links.new(node.outputs["Color"], bsdf.inputs["Base Color"])
    return mat
