"""A common rest-space grain through the junctions, fixed to triangulated wood."""

import numpy as np


def seam_distance(p, edges, border, limit):
    """Shortest paths on the wood, so adjacent unconnected branches stay separate."""
    x, y = edges.T
    dst = np.full(len(p), limit, "f")
    if not len(border):
        return dst
    dst[border] = 0
    # Reject vertices farther than the seam band with a conservative spatial bin.
    # Inside that bin use surface distance, rather than distance through space.
    origin = p.min(0)
    cell = limit * 1.24
    dim = np.ceil((p.max(0) - origin) / cell).astype("i") + 6
    pitch = np.array([1, dim[0], dim[0] * dim[1]], "i")
    codes = np.empty(len(p), "i")
    for start in range(0, len(p), 262144):
        sl = slice(start, start + 262144)
        codes[sl] = ((p[sl] - origin) / cell).astype("i") @ pitch + pitch.sum() * 2
    occupied = np.zeros(int(np.prod(dim)), "?")
    for shift in np.ndindex(3, 3, 3):
        occupied[codes[border] + int((np.array(shift) - 1) @ pitch)] = True
    keep = occupied[codes]
    left, right = edges[keep[x] & keep[y]].T
    length = np.linalg.norm(p[left] - p[right], axis=1)
    for _ in range(128):
        a = dst[left]
        b = dst[right]
        ab = a + length < b
        ba = b + length < a
        if not ab.any() and not ba.any():
            break
        np.minimum.at(dst, right[ab], a[ab] + length[ab])
        np.minimum.at(dst, left[ba], b[ba] + length[ba])
    return dst


def chart_edges(f, chart, uv):
    """Seed the full faces whose transported UVs cannot be interpolated.

    This includes the third vertex of a cut triangle and folds on the same
    member. Otherwise even a very narrow twig can retain a one-triangle seam.
    """
    covered = np.zeros(len(chart), "?")
    for i in range(0, len(f), 131072):
        tri = f[i : i + 131072]
        labels = chart[tri]
        q = uv[tri]
        delta = q[:, 1:] - q[:, :1]
        delta -= np.round(delta)
        cut = np.any(labels[:, 1:] != labels[:, :1], axis=1)
        cut |= np.max(np.abs(delta), axis=(1, 2)) > 0.108
        covered[tri[cut].ravel()] = True
    return np.flatnonzero(covered)


def growth_seams(kind, frame, p, e, age, border, normal, field, lookup, center, gain):
    """The same tissue grows over a union, including all three-way crotches.

    The three projections are directions on the resting wood, independent of
    the final camera, the wind or the choice of neighbouring UV island.
    """
    radius = {"Oak": 0.162, "Pine": 0.098, "Willow": 0.141}[kind]
    # Keep the cost local. On a thin branch the transition is correspondingly
    # narrower. All vertices sharing an island edge are entirely common tissue.
    dist = seam_distance(p, e, border, radius)
    w = np.zeros(len(p), "f")
    delta = np.zeros(len(p), "f")
    extra = np.zeros((len(p), 3), "f")
    weights = np.zeros((len(p), 3), "f")
    ids = np.flatnonzero(dist < radius)
    for i in range(0, len(ids), 131072):
        loc = ids[i : i + 131072]
        q = p[loc]
        x, y, z = q.T
        bends = np.column_stack(
            [
                0.041 * np.sin(2.9 * z + 1.27 * y) + 0.025 * np.sin(4.0 * x + 0.89 * y),
                0.052 * np.cos(2.4 * z - 1.37 * x) - 0.019 * np.cos(5.1 * y + 0.61 * x),
                0.055 * np.sin(2.77 * x + 2.4 * y) - 0.051 * np.sin(1.66 * y - 1.5 * z),
            ]
        )
        r = q + bends
        # A smooth Lp partition of unity, favouring the least foreshortened plane.
        # The same weights drive the albedo and small-scale relief inside Blender.
        weights3 = normal[loc] ** 4
        weights3 /= np.maximum(weights3.sum(axis=1, keepdims=True), 1.0e-7)
        weights[loc] = weights3
        extra[loc] = r
        h = np.zeros(len(loc), "f")
        for axis, (u, v) in enumerate(((1, 2), (0, 2), (0, 1))):
            h += weights3[:, axis] * lookup(field, r[:, [u, v]] / np.array([frame[1], frame[2]], "f"))
        # A mild height-sensitive edge follows crevices. No colour-only feather.
        width = np.clip(1.07 * age[loc, 0], 0.043, radius)
        t = (dist[loc] / width - 0.156) / 0.83
        t = np.clip(t - (h - center) * 0.98 * np.sin(np.pi * np.clip(t, 0, 1)), 0.0, 1.0)
        w[loc] = 1 - t * t * (3.0 - 2.0 * t)
        delta[loc] = (h - center) * gain * np.clip(age[loc, 0] / 0.238, 0.092, 1.0)
    assert np.all(w[border] == 1.0), "A collar edge still exposes two UV charts"
    return w, delta, extra, weights
