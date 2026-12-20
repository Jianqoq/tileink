"""Create a watertight scaffold from fleshy, collared primary limbs.

Only stock Blender operators are required. Voxelisation is done once during
authoring. There is no remeshing or changing topology during animation.
"""

import bpy
from junction import growth_seams, chart_edges
import numpy as np
from framework import frame_of, unit, TAU

# Width and height of sample in metres, relief centre, excursion, U repetitions.
BARK = {
    "Oak": ("jolcham_oak_bark_01", 1.0, 2.0, 0.513, 0.081, 3.0),
    "Pine": ("knotted_pine_bark", 1.7, 1.7, 0.609, 0.103, 1.0),
    "Willow": ("bark_willow_02", 2.15, 2.15, 0.551, 0.054, 1.0),
}


def squash(p, inverse=False):
    """Spend the smallest voxels at eye level. Continuous through the knee."""
    z = np.maximum(0, p[:, 2] - 2.91)
    gain = 0.454
    if inverse:
        p[:, :2] *= np.exp(z * gain)[:, None]
        p[:, 2] += np.expm1(z * gain) / gain - z
    else:
        p[:, :2] /= (1 + z * gain)[:, None]
        p[:, 2] += np.log1p(z * gain) / gain - z
    return p


def blank(limb, kind, chart):
    path = limb.path
    rad = limb.radii
    phase = limb.phase
    role = limb.role
    n = len(path)
    s = np.r_[0, np.cumsum(np.linalg.norm(np.diff(path, axis=0), axis=1))]
    t = s[:, None] / s[-1]
    tangent = unit(np.gradient(path, axis=0))
    a, b = frame_of(tangent)
    sides = {"trunk": 128, "root": 32, "leader": 72, "scar": 86, "limb": 38}[role]
    u = np.arange(sides)[None, :] / sides
    phi = u * TAU + phase
    d = a[:, None, :] * np.cos(phi)[..., None] + b[:, None, :] * np.sin(phi)[..., None]
    shape = phi + 0.23 * np.sin(t * 4 + phase) + 0.069 * np.sin(t * 13 + phi * 3.0)
    radial = (
        0.061 * np.sin(3 * shape + phase)
        + 0.035 * np.sin(5 * shape - 0.56)
        + 0.018 * np.cos(8 * shape + 0.33)
        + 0.011 * np.cos(13 * shape - 0.4)
    )
    if role == "trunk":
        radial *= dict(Pine=0.36, Oak=0.83, Willow=0.82)[kind]
        radial += (
            0.102
            * np.maximum(0, np.sin(phi * 7 + 1.3 + np.sin(phi * 3))) ** 2
            * np.exp(-1.7 * np.maximum(path[:, 2:], 0))
        )
        radial += 0.012 * np.sin(16 * phi + 0.53 * np.sin(t * 11) + np.sin(phi * 8)) + 0.005 * np.cos(
            27 * phi + phase + 1.72 * t
        )
        if kind == "Willow":
            radial += 0.055 * np.sin(4 * phi + 1.3 * t)
        if kind == "Oak":
            radial += 0.042 * np.cos(2 * phi + 0.2 * t)
    elif role == "root":
        radial += 0.153 * np.abs(d[:, :, 2])
    else:
        # A built-up lower lip under the branch, with a squeezed bark ridge
        # above. The outward boundary depends on the angle of insertion.
        parent = limb.parent_direction
        perpendicular = unit(tangent[1] - np.dot(tangent[1], parent) * parent)
        perp = np.dot(path - path[0], perpendicular)[:, None]
        side = np.einsum("ijk,k->ij", d, perpendicular)
        up = np.einsum("ijk,k->ij", d, parent)
        lip = (perp + side * rad[:, None] - limb.parent_radius) / max(0.027, rad[0])
        bottom = np.maximum(0, -up)
        top = np.maximum(0, up)
        radial += (0.29 + 0.35 * bottom) * np.exp(-np.square((lip - 0.09) / (0.69 + 0.49 * bottom)))
        radial += 0.117 * top * np.exp(-np.square((lip - 0.32) / 0.193))
        radial += 0.052 * np.exp(-np.square((lip - 0.69) / 0.143)) * (0.73 + 0.24 * np.sin(6 * phi))
        radial += 0.034 * np.sin(phi * 5.3 + np.sin(phi * 2) * 0.6) * np.exp(-np.square((lip - 0.5) / 1.5))
        if role == "scar":
            radial -= 0.13 * np.exp(-np.square((t - 0.83) / 0.11))
    verts = path[:, None, :] + d * (rad[:, None] * (1 + radial))[..., None]
    if role == "scar":
        # Sliver-like split end, worn down unevenly, with a recessed centre.
        z = (
            0.21 * np.cos(phi * 3 + 0.44)
            + 0.168 * np.sin(phi * 9)
            + 0.25 * np.sin(phi)
            + 0.123 * np.cos(18 * phi + phase)
            + 0.082 * np.sin(31 * phi - 0.95)
        )
        tip_span = max(0.04, s[-1] - limb.parent_radius)
        progression = np.clip((s - s[-1]) / tip_span + 1.0, 0.0, 1.0)[:, None]
        chips = np.clip(z * rad[-1], -0.245 * tip_span, 0.37 * tip_span)
        verts += progression[..., None] ** 3 * chips[..., None] * tangent[-1]
    last = path[-1] - (0.38 * rad[-1] if role == "scar" else 0.0) * tangent[-1]
    p = np.vstack((verts.reshape(-1, 3), path[0], last))
    k = np.arange((n - 1) * sides)
    m = k + 1 - sides * ((k + 1) % sides == 0)
    f = np.stack((k, m, m + sides, k, m + sides, k + sides), 1).reshape(-1, 3)
    bot = np.arange(sides)
    end = bot + (n - 1) * sides
    f = np.vstack(
        (
            f,
            np.stack((np.roll(bot, -1), bot, bot * 0 + n * sides), 1),
            np.stack((end, np.roll(end, -1), bot * 0 + n * sides + 1), 1),
        )
    )
    _, width, height, _, _, copies = BARK[kind]
    # Transport a periodic coordinate through the remesh; no UV tear across U=0.
    # Compute material distance on the expanded wood surface. Centreline
    # distance alone compresses the inside of a turn, and a constant repetition
    # count chosen from the thin tip severely stretches a broad branch collar.
    seg = np.linalg.norm(np.roll(verts, -1, axis=1) - verts, axis=2)
    perimeter = seg.sum(1, keepdims=True)
    if role != "trunk":
        band = (t[:, 0] > 0.11) & (t[:, 0] < 0.57)
        copies = max(1.0, np.floor(np.quantile(perimeter[band], 0.72) / width + 0.46))
    frac = (np.cumsum(seg, axis=1) - seg) / perimeter
    displace = frac - u
    for _ in range(6):
        displace[1:-1] = 0.25 * (displace[:-2] + displace[2:]) + 0.50 * displace[1:-1]
    # Keep the same winding along a ray of the cambium. Following every
    # change of radius here skews the grain across a local swelling.
    flow = TAU * (u + 0.22 * displace + 0.61 * np.mean(displace, axis=0, keepdims=True)) * copies + phase
    # The outer side travels farther. Limit shear from locally overlapping
    # source rings by blending arc length into centreline distance near folds.
    segment = np.linalg.norm(np.diff(verts, axis=0), axis=2)
    dt = np.diff(s)[:, None]
    rate = segment.clip(0.56 * dt, 1.71 * dt)
    for _ in range(7):
        rate = 0.25 * np.roll(rate, 1, axis=1) + 0.5 * rate + 0.25 * np.roll(rate, -1, axis=1)
    target = (perimeter[:-1] + perimeter[1:]) * 0.5 / (width * copies)
    delta = (
        dt * 0.65 + 0.35 * rate.mean(axis=1, keepdims=True) + 0.25 * (rate - rate.mean(axis=1, keepdims=True))
    )
    # A narrow branch can wrap only a single copy. Retain the scale of
    # cracks in both directions rather than pulling them along its length.
    if role in ("limb", "root", "scar"):
        axial = np.clip(0.035 + 0.957 * target, 0.117, 1.45)
    else:
        axial = 0.19 + 0.81 * np.clip(target, 0.64, 1.48)
    steps = delta / (height * axial)
    v = np.vstack((np.zeros((1, sides)), np.cumsum(steps, axis=0))) + phase
    if role == "trunk":
        flow = phi * copies + 0.067 * np.sin(4 * t + phase) + 0.026 * np.sin(t * 8.0 + phi)
        warp = np.minimum(rad[:, None] * 0.046, 0.018)
        v = s[:, None] / height + warp * (np.cos(phi * 2 + phase) + 0.22 * np.sin(phi * 5 + t * 8)) + phase
    coords = np.stack((np.cos(flow), np.sin(flow), v), 2).reshape(-1, 3)
    coords = np.vstack((coords, coords[0], coords[-1]))
    # Age, length and chart. These are geometry attributes, not a baked colour.
    age = np.column_stack((np.repeat(rad, sides), np.repeat(s, sides), np.full(n * sides, chart)))
    age = np.vstack((age, age[0], age[-1]))
    return p, f, coords, age


def smooth(p, edges, n, weight=0.46):
    """Small mean-curvature flow on the primary skeleton before bark grows."""
    count = np.bincount(edges.ravel(), minlength=len(p)).clip(1)
    src, dst = edges.T
    for _ in range(n):
        for axis in range(3):
            a = p[:, axis]
            total = np.bincount(src, a[dst], minlength=len(p)) + np.bincount(dst, a[src], minlength=len(p))
            p[:, axis] = (1 - weight) * a + weight * total / count


def vectors(mesh, name):
    a = np.empty((len(mesh.vertices), 3), "f")
    mesh.attributes[name].data.foreach_get("vector", a.ravel())
    return a


def height(field, uv):
    h, w = field.shape
    x = uv[:, 0] * w - 0.5
    y = uv[:, 1] * h - 0.5
    i = np.floor(x).astype("i")
    j = np.floor(y).astype("i")
    dx = (x - i).astype("f")
    dy = (y - j).astype("f")
    a = field[j % h, i % w] * (1.0 - dx) + field[j % h, (i + 1) % w] * dx
    b = field[(j + 1) % h, i % w] * (1.0 - dx) + field[(j + 1) % h, (i + 1) % w] * dx
    return a * (1.0 - dy) + b * dy


def lift_bark(kind, p, normal, coords, age, edges, relief, voxel, chart, faces):
    _, width, h, center, strength, _ = BARK[kind]
    uv = np.column_stack((np.arctan2(coords[:, 1], coords[:, 0]) / TAU, coords[:, 2])).astype("f")
    r = age[:, 0].clip(0.015)
    # Averages of adjacent samples reduce stair-stepping in deep clefts.
    along = np.zeros_like(uv)
    around = np.zeros_like(uv)
    along[:, 1] = voxel * 0.39 / h
    around[:, 0] = voxel * 0.43 / np.minimum(width, TAU * r)
    dep = (
        0.48 * height(relief, uv)
        + 0.13
        * (
            height(relief, uv + along)
            + height(relief, uv - along)
            + height(relief, uv + around)
            + height(relief, uv - around)
        )
        - center
    )
    lift = dep * strength * np.clip(r / 0.238, 0.092, 1.0)
    nearby = np.minimum(0.037, r * 0.108)
    lift = np.clip(lift, -nearby, nearby)
    border = chart_edges(faces, chart, uv)
    w, skin, other, blend = growth_seams(
        kind, BARK[kind], p, edges, age, border, normal, relief, height, center, strength
    )
    print("Continuous junctions", kind, len(border), "boundary vertices, all supported", flush=True)
    lift = lift * (1 - w) + np.clip(skin, -nearby, nearby) * w
    p += normal * lift[:, None]
    return uv, (w, other, blend)


def connected(edges, count):
    # Strip enclosed voids and tip fragments introduced by rasterisation.
    # Each returned member of the frame must be part of the same skin.
    a, b = edges.T
    roots = np.arange(count, dtype="i")
    while True:
        left = roots[a]
        right = roots[b]
        if np.array_equal(left, right):
            break
        np.minimum.at(roots, np.maximum(left, right), np.minimum(left, right))
        roots = roots[roots]
        roots = roots[roots]
    ids, sizes = np.unique(roots, return_counts=True)
    largest = ids[np.argmax(sizes)]
    keep = roots == largest
    if keep.mean() < 0.996:
        raise ValueError("A principal limb detached. Adjust the skeleton or reduce the voxel size.")
    return keep


def union(framework, mesh_for, attr, object_for, collection, relief, draft, macro=False):
    pieces = []
    triangles = []
    polar = []
    age = []
    count = 0
    for i, limb in enumerate(framework.members):
        p, f, coord, thick = blank(limb, framework.kind, i)
        pieces.append(p)
        triangles.append(f + count)
        polar.append(coord)
        age.append(thick)
        count += len(p)
    m = mesh_for("Scaffold blank", squash(np.concatenate(pieces)), np.concatenate(triangles))
    attr(m, "polar", np.concatenate(polar))
    attr(m, "age", np.concatenate(age))
    o = object_for(collection, "Temporary scaffold blank", m)
    view = bpy.context.view_layer
    bpy.ops.object.select_all(action="DESELECT")
    view.objects.active = o
    o.select_set(True)
    voxel = 0.0085 if draft else (0.0021 if macro else 0.00485)
    m.remesh_voxel_size = voxel
    m.use_remesh_fix_poles = False
    m.use_remesh_preserve_volume = True
    m.use_remesh_preserve_attributes = True
    if bpy.ops.object.voxel_remesh() != {"FINISHED"}:
        raise RuntimeError("Primary union failed")
    m = o.data
    p = np.empty((len(m.vertices), 3), "f")
    m.vertices.foreach_get("co", p.ravel())
    squash(p, True)
    e = np.empty((len(m.edges), 2), "i")
    m.edges.foreach_get("vertices", e.ravel())
    coords = vectors(m, "polar")
    age = vectors(m, "age")
    f = np.empty((len(m.loop_triangles), 3), "i")
    m.loop_triangles.foreach_get("vertices", f.ravel())
    print(
        "Fused mesh",
        framework.kind,
        len(p),
        len(f),
        "charts",
        np.min(age[:, 2]),
        np.max(age[:, 2]),
        flush=True,
    )
    smooth(p, e, 5 if draft else 8, 0.49)
    m.vertices.foreach_set("co", p.ravel())
    m.update()
    normal = np.empty_like(p)
    m.vertices.foreach_get("normal", normal.ravel())
    bpy.data.objects.remove(o, do_unlink=True)
    bpy.data.meshes.remove(m)
    keep = connected(e, len(p))
    if not keep.all():
        print("Enclosed or isolated vertices discarded", int(np.count_nonzero(~keep)), flush=True)
        indices = np.cumsum(keep, dtype="i") - 1
        f = indices[f[keep[f[:, 0]]]]
        e = indices[e[keep[e[:, 0]]]]
        p, age, coords, normal = (q[keep] for q in (p, age, coords, normal))
    del keep
    chart = np.rint(age[:, 2]).astype("i").clip(0, len(framework.members) - 1)
    uv, joints = lift_bark(framework.kind, p, normal, coords, age, e, relief, voxel, chart, f)
    del normal, coords
    # Plane fit for the recessed, splintered end of each damaged limb.
    # Keep exposed fibres separate from the longitudinal outer bark.
    cap = np.zeros(len(p), "?")
    cross_section = {}
    for j, member in enumerate(framework.members):
        if member.role != "scar":
            continue
        ids = np.flatnonzero(chart == j)
        if not len(ids):
            continue
        axis = member.tangent(0.97)
        a, b = frame_of(axis[None, :])
        tip = member.path[-1]
        radius = member.radii[-1]
        rel = p[ids] - tip
        xy = rel @ np.stack((a[0], b[0])).T / radius
        h = rel @ axis / radius
        r = np.linalg.norm(xy, axis=-1)
        angle = np.arctan2(xy[:, 1], xy[:, 0])
        phase = member.phase
        fibres = np.sin(41 * angle + 1.8 * np.sin(17 * angle) + phase)
        fracture = np.cos(angle * 7 + 0.6) + 0.46 * np.sin(21 * angle) + 0.38 * fibres
        # A fragment may be offset on the outside of the lip, never on the
        # parent-facing part of a stump. Use a compact, smooth axial falloff.
        t = np.clip((h + 0.684) * 2.44, 0.0, 1.0)
        depth = t * t * (3.0 - 2.0 * t) * np.clip((1.31 - r) * 4.9, 0.0, 1.0)
        assert np.max(depth[h <= -1.0], initial=0.0) == 0.0
        taper = np.exp(-np.square((r - 0.86) / 0.34))
        split = 0.093 * fracture * taper - 0.131 * np.exp(-np.square((r - 0.21) / 0.444))
        # Jagged fibre bundles with different depths and lengths. The cut
        # crosses the growth rings. Do not stamp periodic waves in the wood.
        rng = np.random.default_rng([j, 331])
        for _ in range(38):
            theta = rng.uniform(0.0, TAU)
            rot = np.array([[np.cos(theta), np.sin(theta)], [np.sin(theta), -np.cos(theta)]], "f")
            u, v = ((xy - rng.uniform(-0.82, 0.82, 2)) @ rot).T
            width = rng.uniform(0.018, 0.086)
            length = rng.uniform(0.089, 0.449)
            split += rng.uniform(-0.15, 0.17) * np.exp(-np.square(u / width) - np.square(v / length))
        p[ids] += (depth * split * radius)[:, None] * axis
        cap[ids] = (h > -0.497 - 0.121 * fracture) & (r < 1.041 - 0.103 * np.cos(13 * angle))
        cross_section[j] = (tip, np.stack((a[0], b[0])).T * (0.297 / radius))
    tex = np.empty((len(f), 3, 2), "f")
    slots = np.zeros(len(f), "i")
    role = np.array([s.role for s in framework.members])
    if framework.kind == "Pine":
        # Scots pine acquires copper tones in younger tissue. Never change
        # material at a branch junction. Age varies continuously across it.
        t = np.clip(
            (p[:, 2] - 3.85 + 0.27 * np.sin(p[:, 0] * 4.0) + 0.14 * np.sin(p[:, 1] * 9.0)) * 0.225, 0.0, 1.0
        )
        red = t * t * (3.0 - 2.0 * t)
        juvenile = (role[chart] == "limb").astype("f")
        maturity = np.clip((age[:, 1] - 0.28) * 0.877, 0.0, 1.0)
        taper = juvenile * maturity * maturity * (3.0 - 2.0 * maturity) * (1.0 - joints[0])
        red += taper * (0.76 - red * 0.76)
        joints = (*joints, red)
    scar = role == "scar"
    del e
    # Keep one chart per triangle. Estimate UV derivatives in the local tangent
    # frame instead of interpolating unrelated centres across a joining edge.
    for start in range(0, len(f), 131072):
        sl = slice(start, start + 131072)
        faces = f[sl]
        q = uv[faces]
        q[:, 1:] -= np.round(q[:, 1:] - q[:, :1])
        cid = chart[faces]
        main = np.where(cid[:, 1] == cid[:, 2], cid[:, 1], cid[:, 0])
        broken = np.any(cid != main[:, None], axis=1)
        jumps = np.max(np.abs(q[:, 1:] - q[:, :1]), axis=(1, 2))
        bad = broken | (jumps > 0.108)
        if bad.any():
            b = faces[bad]
            ids = cid[bad]
            # Use a valid chart edge to carry the local grain through the last
            # half-cell. A mirrored UV jump would appear as a sharp white seam.
            first = np.argmax(ids == main[bad, None], axis=1)
            i = np.arange(len(b))
            k = b[i, first]
            delta = p[b] - p[k, None]
            u = uv[k, None].copy()
            direction = np.empty((len(b), 3), "f")
            for member in np.unique(main[bad]):
                select = main[bad] == member
                line = framework.members[member].path
                s = np.r_[0.0, np.cumsum(np.linalg.norm(np.diff(line, axis=0), axis=1))]
                j = (np.searchsorted(s, age[k[select], 1]) - 1).clip(0, len(line) - 2)
                direction[select] = unit(line[j + 1] - line[j])
            n = unit(np.cross(delta[:, 1] - delta[:, 0], delta[:, 2] - delta[:, 0]))
            side = unit(np.cross(direction, n))
            q[bad] = u + np.stack(
                (
                    np.einsum("ijk,ik->ij", delta, side) / np.clip(age[k, 0, None] * TAU, 0.153, 1.94),
                    np.einsum("ijk,ik->ij", delta, direction) / BARK[framework.kind][2],
                ),
                2,
            )
        tex[sl] = q
        # Broken wood is visible on the faces of damaged, dead branches.
        cut = scar[main] & (np.sum(cap[faces], axis=1) >= 2)
        for j in np.unique(main[cut]):
            ids = (main == j) & cut
            tip, proj = cross_section[j]
            tex[sl][ids] = 0.5 + (p[faces[ids]] - tip) @ proj
            slots[sl][ids] = 1
    return p, f, tex, slots, joints
