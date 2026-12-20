"""Tufted fescue, ripening culms, low meadow and a wind field with pinned roots."""

import numpy as np
from framework import TAU, UP, az, unit
from surfaces import surface, texture, noise
from wind import tools
import bpy


def ground(x, y):
    local = (
        -0.067
        + 0.038 * np.cos(1.66 * x + 0.81 * y)
        + 0.060 * np.sin(0.77 * y - 0.37 * x)
        + 0.046 * np.cos(0.54 * x - 0.76 * y)
    )
    fold = np.clip((np.abs(x) - 14.0) / 21.0, 0, 1) + np.clip((y - 4.0) / 25.0, 0, 1)
    hill = 0.51 + 0.43 * np.sin(0.21 * x + 0.14 * y) + 0.23 * np.sin(0.51 * y + 0.07 * x)
    return local + 0.97 * fold * hill + np.clip((y - 12.0) * 0.064, 0, 3.0)


def meadow_surface():
    # Interleaved dry stems, wet soil, shaded crowns and open turf. Most of
    # this surface is occluded by independent grass geometry in close shots.
    shade, bsdf = surface("Loam and short grass", (0.081, 0.116, 0.041), 0.94)
    tex = shade.node_tree.nodes.new("ShaderNodeTexImage")
    tex.location = (-616, 180)
    rng = np.random.default_rng(842)
    n = 1536
    v, u = (np.indices((n, n), dtype="f") + 0.5) / n

    def nt(k):
        return noise(u, v, k, k, rng)

    cover = np.clip(
        0.54 + 0.57 * nt(13) + 0.31 * nt(31) + 0.16 * nt(112) + 0.26 * nt(274) + 0.26 * nt(633), 0, 1
    )
    micro = nt(511) * 0.29 + nt(1119) * 0.42 + 0.18 * rng.normal(size=(n, n)).astype("f")
    rgb = (np.array([76.0, 62.0, 43.0]) + cover[..., None] * np.array([-23.0, 16.0, -12.0])) * (
        0.92 + 0.33 * nt(31) + micro
    )[..., None]
    tex.image = texture("Loam • soil duvet", np.clip(rgb / 255.0, 0.012, 0.66), False)
    shade.node_tree.links.new(tex.outputs[0], bsdf.inputs["Base Color"])
    return shade


def leaves_shader():
    mat, b = surface("Meadow   /   fescue", (0.077, 0.162, 0.018), 0.61)
    b.inputs["Specular IOR Level"].default_value = 0.21
    b.inputs["Thin Wall"].default_value = True
    b.inputs["Subsurface Weight"].default_value = 0.18
    b.inputs["Subsurface Scale"].default_value = 0.0012
    nt = mat.node_tree
    tex = nt.nodes.new("ShaderNodeTexImage")
    tex.location = (-612, 235)
    n = 640
    v, u = (np.indices((n, 128), dtype="f") + 0.5) / np.array([n, 128], "f")[:, None, None]
    rng = np.random.default_rng(312)
    colors = [
        [73, 103, 39],
        [122, 135, 48],
        [72, 117, 39],
        [90, 107, 31],
        [76, 98, 33],
        [108, 133, 47],
        [80, 105, 36],
        [138, 145, 54],
        [96, 129, 52],
        [109, 117, 51],
        [49, 90, 31],
        [87, 97, 33],
        [168, 131, 63],
        [161, 148, 82],
        [156, 125, 55],
        [188, 171, 105],
    ]
    blades = []
    for j, color in enumerate(colors):
        ridge = np.exp(-(((u - 0.5) / 0.036) ** 2))
        grain = noise(u, v, 36, 4, rng) * 0.079 + noise(u, v, 47, 83, rng) * 0.026
        edge = np.clip((np.abs(u - 0.5) - 0.424) * 12, 0.0, 1.0)
        base = np.array(color) * (0.38 + 0.69 * np.sqrt(v) + ridge * 0.21 + grain + edge * 0.13)[..., None]
        wear = np.clip((v + 0.077 * noise(u, v, 11, 5, rng) - rng.uniform(0.73, 1.097)) * 8, 0.0, 1.0)
        base += np.array([42.0, 17.0, 19.0]) * wear[..., None]
        blades.append(base)
    tex.image = texture(
        "Fescue • sixteen stems", np.clip(np.concatenate(blades, 1) / 255.0, 0.006, 0.97), False
    )
    nt.links.new(tex.outputs[0], b.inputs["Base Color"])
    return mat


def wind_field():
    g = bpy.data.node_groups.new("Ripple   /   anchored basal growth", "GeometryNodeTree")
    g.is_modifier = True
    g.interface.new_socket(name="Geometry", in_out="INPUT", socket_type="NodeSocketGeometry")
    for key, value, lo, hi in [
        ("Strength", 1.0, 0.0, 3.0),
        ("Direction", 18.0, 0.0, 360.0),
        ("Loop frames", 144.0, 12.0, 1200.0),
    ]:
        x = g.interface.new_socket(name=key, in_out="INPUT", socket_type="NodeSocketFloat")
        x.default_value = value
        x.min_value = lo
        x.max_value = hi
    g.interface.new_socket(name="Geometry", in_out="OUTPUT", socket_type="NodeSocketGeometry")
    node, wire, scalar, vector, read, rotate = tools(g)
    ctrl = node("NodeGroupInput", "Settings", -6, 2).outputs
    clock = node("GeometryNodeInputSceneTime", "Timeline", -6, 4)
    i = scalar("SUBTRACT", -5, 4, clock.outputs["Frame"], 1.0)
    period = scalar("ROUND", -5, 2, ctrl["Loop frames"])
    t = scalar("FLOORED_MODULO", -4, 4, i, period)
    t = scalar("DIVIDE", -3, 4, t, period)
    t = scalar("MULTIPLY", -2, 4, t, TAU)
    angle = scalar("RADIANS", -4, 1, ctrl["Direction"])
    axis = rotate((1.0, 0.0, 0.0), (0.0, 0.0, 1.0), angle, -3, 1, "Wind direction")
    base = read("tiller", "FLOAT_VECTOR", -6, -1)
    travel = vector("DOT_PRODUCT", -2, 1, axis, base)
    axisz = node("ShaderNodeSeparateXYZ", "Distance above ground", -4, -1.4)
    wire(axisz.inputs[0], base)
    waves = []
    for j, (freq, speed, gain) in enumerate([(1.0, 0.31, 0.061), (5.0, 1.15, 0.085), (9.0, 3.61, 0.047)]):
        y = 5.0 - 2.86 * j
        a = scalar("MULTIPLY", -1, y, t, freq)
        b = scalar("MULTIPLY", -1, y - 1.24, travel, speed)
        w = scalar("SUBTRACT", 0, y, a, b)
        w = scalar("SINE", 1, y, w)
        waves.append(scalar("MULTIPLY", 2, y, w, gain))
    sway = scalar("ADD", 3, 3, waves[0], waves[1])
    sway = scalar("ADD", 4, 3, sway, waves[2])
    sway = scalar("MULTIPLY", 5, 3, sway, ctrl["Strength"])
    amount = scalar("MULTIPLY", 6, 3, sway, axisz.outputs[2])
    offset = vector("SCALE", 7, 3, axis, amount)
    warp = node("GeometryNodeSetPosition", "Keep tillers rooted", 8, 3)
    wire(warp.inputs[0], ctrl["Geometry"])
    wire(warp.inputs["Offset"], offset)
    sink = node("NodeGroupOutput", "Animated meadow", 9, 3)
    wire(sink.inputs[0], warp.outputs[0])
    return g


def sprouts(rng, xy, near, draft):
    # Every tuft has one habit. Individual blades fan out from the tuft,
    # cross one another, and taper through a rolled, ribbed cross section.
    h = np.clip(
        0.93
        + 0.25 * np.sin(0.93 * xy[:, 0] + 1.28 * xy[:, 1])
        + 0.13 * np.cos(2.37 * xy[:, 1])
        + 0.23 * np.sin(2.1 * xy[:, 0] - 1.21 * xy[:, 1])
        + rng.normal(0, 0.15, len(xy)),
        0.47,
        1.51,
    )
    tuft = rng.uniform(0.139, 0.354, len(xy)) * h
    species = rng.choice(4, len(xy), p=[0.56, 0.22, 0.18, 0.04])
    roots_per = 7 if near else 5
    azimuth = (
        rng.uniform(0, TAU, (len(xy), 1))
        + np.arange(roots_per)[None, :] * 2.39996
        + rng.normal(0.0, 0.22, (len(xy), roots_per))
    ).ravel()
    n = len(azimuth)
    role = np.repeat(species, roots_per)

    def random(lo, hi):
        return rng.uniform(lo, hi, (n, 1)).astype("f")

    reach = random(0.015, 0.06)
    d = az(azimuth).astype("f")
    x = np.repeat(xy, roots_per, axis=0) + reach * d[:, :2]
    base = np.column_stack([x, ground(*x.T) - 0.010 if near else ground(*x.T) - 0.019]).astype("f")
    extent = np.repeat(tuft, roots_per).astype("f")[:, None] * random(0.67, 1.14)
    if not near:
        extent *= 1.27
    # Actual arc length is preserved when pitch changes. A fine midrib creates
    # a small V along the blade, with an independent twist toward the tip.
    segments = (6 if draft else 9) if near else 3
    across = 3 if near else 2
    c = across * segments + 1
    u = np.r_[np.tile(np.linspace(-1, 1, across), segments), 0.0].astype("f")[None, :]
    t = np.r_[np.repeat(np.arange(segments) / segments, across), 1.0].astype("f")[None, :]
    p = np.empty((n, c, 3), "f")
    uv = np.empty((n, c, 2), "f")
    wind = np.empty_like(p)
    turn = random(0.29, 1.93) * np.array([1.0, 0.68, 1.3, 1.07], "f")[role, None]
    yaw = random(0.016, 0.36)
    twist = random(-1.19, 1.3)
    width = random(0.0024, 0.0068) * np.array([0.9, 0.57, 1.34, 0.88], "f")[role, None]
    if not near:
        width *= 1.62
    palette = rng.integers(0, 4, (n, 1)) + role[:, None] * 4
    dry = rng.random(n) < 0.119
    palette[dry] = rng.integers(12, 16, (dry.sum(), 1))
    for i in range(0, n, 4096):
        sl = slice(i, i + 4096)
        axis = d[sl, None, :]
        up = np.asarray([0.0, 0.0, 1.0], "f")
        axis2 = np.cross(up, axis)
        a = yaw[sl] + turn[sl] * t
        z = (np.sin(a) - np.sin(yaw[sl])) / turn[sl]
        b = (np.cos(yaw[sl]) - np.cos(a)) / turn[sl]
        center = base[sl, None, :] + extent[sl, None, :] * (axis * b[..., None] + up * z[..., None])
        normal = np.sin(a)[..., None] * up - np.cos(a)[..., None] * axis
        spin = twist[sl] * (t - 0.13)
        side = np.cos(spin)[..., None] * axis2 + np.sin(spin)[..., None] * normal
        rib = np.cos(spin)[..., None] * normal - np.sin(spin)[..., None] * axis2
        w = width[sl] * np.maximum(0.0, 1.0 - t**1.46) ** 0.663
        p[sl] = center + w[..., None] * (
            side * u[..., None] + rib * ((0.36 - 0.152 * t) * np.abs(u))[..., None]
        )
        uv[sl, :, 0] = (palette[sl] + 0.5 + 0.47 * u) / 16.0
        uv[sl, :, 1] = 0.004 + 0.99 * t
        wind[sl, :, :2] = base[sl, None, :2]
        wind[sl, :, 2] = extent[sl] * t * t
    idx = []
    for j in range(segments - 1):
        for k in range(across - 1):
            b = j * across + k
            idx.extend([(b, b + across, b + 1), (b + 1, b + across, b + across + 1)])
    for k in range(c - across - 1, c - 2):
        idx.append((k, c - 1, k + 1))
    idx = np.array(idx, "i")
    f = (idx[None, :, :] + c * np.arange(n, dtype="i")[:, None, None]).reshape(-1, 3)
    geo = p.reshape(-1, 3), f, uv.reshape(-1, 2)[f], wind.reshape(-1, 3)
    return geo, dict(tufts=len(xy), blades=n, triangles_per_blade=len(idx), triangles=len(f), vertices=n * c)


def panicles(rng, xy):
    """A bent, polygonal culm bears paired spikelets on alternating sides."""
    n = len(xy)
    root = np.column_stack((xy, ground(*xy.T) - 0.014))
    d = az(rng.uniform(0, TAU, n))
    e = np.cross(UP, d)
    height = rng.uniform(0.24, 0.53, (n, 1, 1))
    lean = rng.uniform(0.12, 0.45, (n, 1, 1))

    def grow(u):
        return root[:, None, :] + height * (
            u * UP + lean * u**2 * d[:, None, :] + 0.038 * np.sin(u * 3.0) * e[:, None, :]
        )

    ticks = np.linspace(0.0, 1.0, 17)[None, :, None]
    center = grow(ticks)
    a = np.arange(5) * TAU / 5
    radial = e[:, None, :] * np.cos(a)[None, :, None] + d[:, None, :] * np.sin(a)[None, :, None]
    p = [
        (center[:, :, None, :] + 0.00122 * (1 - 0.54 * ticks[:, :, None, :]) * radial[:, None, :, :]).reshape(
            n, -1, 3
        )
    ]
    weights = [np.repeat(height * ticks**2, 5, axis=1)]
    triangles = []
    for j in range(16):
        for k in range(5):
            first = j * 5 + k
            nxt = j * 5 + (k + 1) % 5
            triangles.extend([(first, first + 5, nxt), (nxt, first + 5, nxt + 5)])
    # Six-sided florets, ending in fine awns. Base and stalk share the same
    # displacement, so no seed can move independently of its attachment.
    v = 85
    for j in range(15):
        u = 0.716 + 0.278 * j / 15.0
        start = grow(np.array([[[u]]]))
        side = d[:, None, :] * np.cos(j * 2.4) + e[:, None, :] * np.sin(j * 2.4)
        normal = np.cross(side, UP)
        vec = unit(UP + rng.uniform(0.18, 0.66, (n, 1, 1)) * side)
        length = rng.uniform(0.014, 0.028, (n, 1, 1)) * (1.0 - 0.33 * j / 15)
        around = np.arange(6) * TAU / 6
        ring = normal * np.cos(around)[None, :, None] + np.cross(normal, vec) * np.sin(around)[None, :, None]
        ring = start + length * (vec * 0.42 + ring * 0.106)
        neck = start + vec * length
        p.extend([start, ring, neck, neck + normal * 0.00038, neck + vec * length * 0.44])
        weights.append(np.repeat(height * u * u, 10, axis=1))
        for k in range(6):
            i = v + 1 + k
            j2 = v + 1 + (k + 1) % 6
            triangles.extend([(v, i, j2), (i, v + 7, j2)])
        triangles.append((v + 7, v + 8, v + 9))
        v += 10
    coords = np.concatenate(p, axis=1)
    wind = np.empty_like(coords)
    wind[:, :, :2] = root[:, None, :2]
    wind[:, :, 2] = np.concatenate(weights, axis=1)[:, :, 0]
    f = (np.arange(n, dtype="i")[:, None, None] * v + np.array(triangles, "i")[None, :, :]).reshape(-1, 3)
    return coords.reshape(-1, 3).astype("f"), f, wind.reshape(-1, 3).astype("f")


def plant(setting, mesh_for, object_for, attr, seed, draft, single=None):
    rng = np.random.default_rng([seed, 3291])
    x = np.r_[np.linspace(-148, -20, 167), np.linspace(-19.95, 20, 513), np.linspace(20.1, 148, 167)]
    y = np.r_[np.linspace(-138, -14, 76), np.linspace(-13.9, 15, 297), np.linspace(15.1, 133, 193)]
    x, y = np.meshgrid(x, y)
    p = np.stack((x, y, ground(x, y)), axis=-1).reshape(-1, 3)
    k = np.arange(x.size).reshape(x.shape)[:-1, :-1].ravel()
    w = x.shape[1]
    f = np.stack([k, k + 1, k + w, k + w, k + 1, k + w + 1], axis=1).reshape(-1, 3)
    m = mesh_for("Undergrowth", p, f, p[f, :2] / 5.7)
    m.materials.append(meadow_surface())
    object_for(setting, "Understory", m)
    wind = wind_field()
    mat = leaves_shader()
    stats = {}

    def specimen_filter(xy):
        if single is None:
            return xy
        return xy[np.abs(xy[:, 0] - single) < 10.65 + 0.96 * np.sin(xy[:, 1] * 2.7)]

    for near in [True, False]:
        if near:
            n = 8240 if draft else 24100
            xy = rng.uniform([-15.8, -4.6], [15.8, 5.9], (n, 2))
            if single is not None:
                xy[:, 0] += single
            hot = rng.uniform([3.27, -2.1], [5.91, -0.09], (893 if draft else 1908, 2))
            if single is None:
                xy = np.concatenate([xy, hot])
            strength = np.sin(xy[:, 0] * 1.22 + xy[:, 1] * 1.8) + np.cos(xy[:, 1] * 2.44)
            xy = xy[(strength + rng.uniform(-2.0, 2.0, len(xy))) > -2.41]
            xy = specimen_filter(xy)
            stems = xy[rng.random(len(xy)) < (0.068 if draft else 0.103)]
        else:
            n = 23776 if draft else 86412
            # The ground extends past both oblique views. Thin out in broken
            # patches below the distant tree line, never on a straight strip.
            xy = rng.uniform([-29, -27], [29, 34], (n, 2))
            x0, y0 = xy.T
            edge = np.maximum(np.abs(x0) - 18, np.maximum(-y0 - 19, y0 - 13))
            coverage = 1.0 - np.clip((edge + 2.5 * np.sin(0.65 * y0 + 0.91 * x0)) / 12.4, 0.0, 1.0)
            xy = xy[rng.random(len(xy)) < coverage]
            overlap = (
                (np.abs(xy[:, 0] - (single or 0.0)) < (14.9 if single is None else 9.5))
                & (xy[:, 1] > -3.9)
                & (xy[:, 1] < 5.2)
            )
            xy = xy[~overlap]
            if single is not None:
                xy = xy[np.abs(xy[:, 0] - single) < 16.2]
        name = "Fescue • near" if near else "Fescue • distance"
        (v, ids, st, weights), stats[name] = sprouts(rng, xy, near, draft)
        tufts = mesh_for(name, v, ids, st)
        tufts.materials.append(mat)
        attr(tufts, "tiller", weights)
        tufts.update()
        obj = object_for(setting, name, tufts)
        obj["part"] = "Grass"
        obj.modifiers.new("Breeze  /  tiller bend", "NODES").node_group = wind
        del v, ids, st, weights
    v, ids, weights = panicles(rng, stems)
    name = "Fescue • inflorescences"
    ears = mesh_for(name, v, ids)
    attr(ears, "tiller", weights)
    for j, color in enumerate([(0.26, 0.211, 0.063), (0.142, 0.14, 0.027), (0.33, 0.273, 0.092)]):
        ears.materials.append(surface("Spikelet " + str(j + 1), color, 0.67)[0])
    slots = rng.choice(3, len(stems), p=[0.4, 0.31, 0.29]).astype("i")
    ears.polygons.foreach_set("material_index", np.repeat(slots, len(ids) // len(stems)))
    ears.update()
    obj = object_for(setting, name, ears)
    obj["part"] = "Grass"
    obj.modifiers.new("Breeze  /  spikelets", "NODES").node_group = wind
    stats[name] = dict(culms=len(stems), triangles=len(ids), vertices=len(v))
    print("Meadow", stats, flush=True)
    return stats
