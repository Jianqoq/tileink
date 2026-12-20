"""Distant woodland made from instanced mesh trees. No cards or backdrop."""

import bpy
import numpy as np
from framework import UP, TAU, az, unit, sample
from surfaces import surface
from meadow import ground
from wind import wind_graph, attach, set_inputs


def timber(points, radii, sides):
    n, count = points.shape[:2]
    tangent = unit(np.gradient(points, axis=1))
    first = np.cross(tangent, np.array([0.437, 0.759, 0.129]))
    u = unit(first)
    v = np.cross(tangent, u)
    theta = TAU * np.arange(sides) / sides
    radial = np.cos(theta)[:, None] * u[:, :, None, :] + np.sin(theta)[:, None] * v[:, :, None, :]
    p = points[:, :, None, :] + radii[:, :, None, None] * radial
    k = np.arange(sides * (count - 1))
    right = k + 1 - sides * ((k + 1) % sides == 0)
    f = np.stack((k, right, right + sides, k, right + sides, k + sides), 1).reshape(-1, 3)
    f = f[None, :, :] + np.arange(n)[:, None, None] * count * sides
    return p.reshape(-1, 3), f.reshape(-1, 3)


def seedling(rng, pine, leaves=34):
    height = rng.uniform(8.9, 12.7)
    tilt = az(rng.uniform(0, TAU)) * rng.uniform(0.22, 1.31)
    z = np.linspace(0, 1, 19)[:, None]
    trunk = height * UP * (z - 0.024) + z**2 * tilt + rng.normal(0, 0.05, (len(z), 3)) * z
    stem = (0.07 if pine else 0.116) * height
    chunks = [timber(trunk[None, :, :], (0.019 + 0.27 * stem * (1 - z.T) ** 0.84), 9)]
    boughs = 51 if pine else 23
    t = np.sort(rng.uniform(0.25 if pine else 0.23, 0.99, boughs))
    o = sample(trunk, t)
    a = 2.4 * np.arange(boughs) + rng.uniform(0.0, 6.28) + rng.normal(0, 0.28, boughs)
    d = az(a)
    length = (1.0 - t**1.82 if pine else (1.0 - t**3) ** 0.51) * rng.uniform(2.71, 4.95, boughs) + 0.09
    rise = UP * (rng.uniform(-0.22, 0.23, boughs) if pine else rng.uniform(0.19, 0.88, boughs))[:, None]
    h = np.linspace(0.0, 1.0, 7)[None, :, None]
    path = o[:, None, :] + length[:, None, None] * ((d + rise)[:, None, :] * h + 0.279 * h**2 * UP)
    path += rng.normal(0, 0.158, path.shape) * np.sqrt(h)
    chunks.append(
        timber(
            path, (0.008 + (0.057 if pine else 0.127) * (1.0 - h[:, :, 0])) * np.ones_like(path[:, :, 0]), 6
        )
    )

    def fans(path, count, size, thick, base):
        o = np.repeat(path, count, axis=0)
        k = len(o)
        ind = rng.integers(1, path.shape[1], k)
        p = o[np.arange(k), ind]
        theta = rng.uniform(0.0, TAU, k)
        d = az(theta) + unit(p - o[:, 0]) * 0.86 + UP * rng.uniform(-0.178, 0.747, (k, 1))
        h = np.linspace(0.0, 1.0, 4)[None, :, None]
        u = unit(d)[:, None, :] * rng.uniform(0.51, 1.177, (k, 1, 1)) * size
        b = p[:, None, :] + h * u + h * h * UP * base + rng.normal(0, 0.09 * size, (k, 4, 3)) * h
        chunks.append(timber(b, np.broadcast_to(0.004 + (1 - h[:, :, 0]) * thick, (k, 4)), 4))
        return b

    secondary = fans(path, 7 if pine else 11, 1.13 if pine else 1.77, 0.037, 0.26)
    tertiary = fans(secondary, 4 if pine else 7, 0.65 if pine else 0.919, 0.012, 0.179)
    pivot = np.repeat(tertiary[:, -1], leaves, axis=0)
    k = len(pivot)
    direction = unit(rng.normal(size=(k, 3)))
    displacement = direction * rng.random((k, 1)) ** 0.35 * rng.uniform(0.19, 0.465, (k, 1))
    centroid = pivot + displacement
    axis = unit(direction * 0.52 + rng.normal(size=(k, 3)))
    basis = unit(np.cross(axis, UP))
    up = np.cross(axis, basis)
    w = rng.uniform(0.033, 0.094, (k, 1))
    span = w * rng.uniform(1.29, 2.65, (k, 1))
    # Each leaf curves along its spine and casts its own shadow.
    leaf = np.stack(
        [
            centroid - axis * span,
            centroid - w * basis,
            centroid + up * w * 0.53,
            centroid + axis * span,
            centroid + w * basis,
        ],
        1,
    )
    f = np.array([(0, 2, 1), (1, 2, 3), (2, 4, 3), (0, 4, 2)])
    faces = (np.arange(k)[:, None, None] * 5 + f).reshape(-1, 3)
    chunks.append((leaf.reshape(-1, 3), faces))
    coords = []
    idx = []
    count = 0
    for p, f in chunks:
        coords.append(p)
        idx.append(f + count)
        count += len(p)
    slots = np.concatenate(
        [
            np.zeros(sum(len(f) for f in idx[:-1]), "i"),
            np.repeat(rng.choice([1, 2, 3, 4], k, p=[0.36, 0.29, 0.28, 0.07]), 4).astype("i"),
        ]
    )
    return np.concatenate(coords), np.concatenate(idx), slots


def woodlot(setting, mesh_for, object_for, seed, light=False):
    rng = np.random.default_rng([7341, seed])
    templates = []
    g = wind_graph()
    shared = surface("Thicket   /   wood", (0.068, 0.048, 0.034), 0.81)[0]
    groups = 6 if light else 11
    totals = []
    for i in range(groups):
        pine = i % 3 == 1
        v, f, slots = seedling(rng, pine, 15 if light else 29)
        m = mesh_for("Woodland %02d" % i, v, f)
        m.materials.append(shared)
        color = (
            np.asarray([0.031, 0.062, 0.025]) if pine else np.asarray([0.075, 0.117, 0.032])
        ) * rng.uniform(0.88, 1.33)
        for j, gain in enumerate([0.73, 0.89, 1.25, 1.67]):
            tone = np.array([1.0 + 0.19 * np.cos(i * 3.1), 1.0, 1.0 + 0.27 * np.sin(i * 1.94)])
            mat, ps = surface("Undergrowth %02d / %d" % (i, j), tuple(color * tone * gain), 0.683)
            ps.inputs["Specular IOR Level"].default_value = 0.21
            ps.inputs["Thin Wall"].default_value = True
            ps.inputs["Subsurface Weight"].default_value = 0.12
            ps.inputs["Subsurface Scale"].default_value = 0.0012
            m.materials.append(mat)
        m.polygons.foreach_set("material_index", slots)
        m.update()
        library = bpy.data.collections.new("Horizon • %02d" % i)
        obj = object_for(library, "Horizon • %02d" % i, m)
        obj["part"] = "Background"
        mod = attach(obj, g, "Pine" if pine else "Oak")
        set_inputs(mod, {"Strength": 0.66, "Phase": float(rng.random())})
        templates.append(library)
        totals.append(len(f))
    # An irregular clearing. Leave gaps behind the crowns so each specimen
    # keeps an identifiable silhouette against the sky.
    count = 0
    visible = 0
    for lo, hi, num, size in [
        (18.0, 36.0, 37, 0.41),
        (33.0, 61.0, 103, 0.69),
        (60.0, 105.0, 178, 0.91),
        (16.0, 36.0, 86, 0.171),
    ]:
        for j in range(num):
            x, y = rng.uniform([-lo * 1.34, lo], [lo * 1.34, hi])
            if y < 42 and abs(x) < 7.8 and rng.random() < 0.76:
                continue
            level = ground(x, y)
            idx = int(rng.integers(len(templates)))
            instance = object_for(setting, "Grove   /   %03d" % (count + 1), None)
            instance.instance_type = "COLLECTION"
            instance.instance_collection = templates[idx]
            # Gaps form under the taller groups. Heights vary in groves,
            # across the full clearing and between adjacent stems.
            grove = 1.0 + 0.203 * np.cos(0.153 * x + 0.079 * y) - 0.148 * np.cos(0.221 * x - 0.092 * y)
            size_var = rng.uniform(0.62, 1.35) * size * grove
            instance.location = (x, y, float(level) - 0.213 * size_var)
            instance.rotation_euler = (
                rng.uniform(-0.06, 0.068),
                rng.uniform(-0.054, 0.066),
                rng.uniform(0, TAU),
            )
            instance.scale = (size_var * 1.31, size_var * 1.21, size_var * rng.uniform(0.79, 1.15))
            instance.empty_display_size = 0.25
            count += 1
            visible += totals[idx]
    return dict(archetypes=groups, instances=count, unique_triangles=sum(totals), instanced_triangles=visible)
