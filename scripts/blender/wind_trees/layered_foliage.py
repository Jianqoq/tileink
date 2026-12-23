"""Offline coverage and diffuse transmission for indexed, two-sided thin sheets.

All vertices use the Tileink local-space position / normal / UV layout. The caller
selects a homogeneous material and supplies its original diffuse transmission.
This approximation assumes independent projected coverage in each small group.
"""

import numpy as np


# Absolute projected area is unchanged by reversing the viewing direction.
DIRECTIONS = np.array(
    [(x, y, z) for x in (-1, 0, 1) for y in (-1, 0, 1) for z in (-1, 0, 1)
     if (x, y, z) > (0, 0, 0)],
    dtype=np.float32,
)


def length(v):
    return np.sqrt((v * v).sum(axis=-1))


def unit(v):
    return v / np.maximum(1e-12, length(v)[..., None])


DIRECTIONS = unit(DIRECTIONS)


def _sum(values, starts):
    return np.add.reduceat(values, starts, axis=0)


def _ranges(faces):
    # A split is safe only if no vertex can be referenced on both sides.
    # Interleaved components stay together. Large ranges will not be reduced.
    left = np.maximum.accumulate(faces.max(axis=1))
    right = np.minimum.accumulate(faces.min(axis=1)[::-1])[::-1]
    starts = np.r_[0, np.flatnonzero(left[:-1] < right[1:]) + 1]
    return starts, np.r_[starts[1:], len(faces)]


def _moments(vertices, faces, starts, ends):
    # Bound temporary memory on assets containing millions of triangles.
    batches = []
    for j in range(0, len(starts), 8192):
        stop = min(j + 8192, len(starts))
        offsets = starts[j:stop] - starts[j]
        triangles = vertices[faces[starts[j]:ends[stop - 1]]]
        p = triangles[:, :, :3]
        n = np.cross(p[:, 1] - p[:, 0], p[:, 2] - p[:, 0]) * 0.5
        area = length(n)
        middle = triangles.mean(axis=1)
        weights = _sum(area, offsets)[:, None]
        mean = _sum(middle * area[:, None], offsets) / np.maximum(weights, 1e-16)
        counts = np.diff(np.r_[offsets, len(n)])
        dp = middle[:, :3] - np.repeat(mean[:, :3], counts, axis=0)
        uv_axis = _sum(dp * area[:, None] * middle[:, 7:8], offsets)
        projections = [_sum(abs((n * d).sum(axis=1)), offsets) for d in DIRECTIONS]
        batches.append(np.column_stack((mean, _sum(n, offsets), weights, uv_axis, *projections)))
    return np.vstack(batches)


def _fit(projections, extent, normals, starts, counts, tau):
    # Project the group's enclosing box. Conditional on this footprint, q is
    # the fraction intercepted by each sheet. A hit can transmit diffuse energy
    # even when there is no unobstructed line of sight through the group.
    box_faces = extent[:, [1, 2, 0]] * extent[:, [2, 0, 1]]
    numerator = np.zeros(len(starts))
    denominator = np.zeros(len(starts))
    energy = np.zeros(len(starts))
    opacity = np.zeros(len(starts))
    for i, direction in enumerate(DIRECTIONS):
        footprint = np.maximum((box_faces * abs(direction)).sum(axis=1), 1e-12)
        q = np.clip(projections[:, i] / np.repeat(footprint, counts), 0, 1)
        clear = np.multiply.reduceat(1.0 - q, starts)
        through = np.multiply.reduceat(1.0 - (1.0 - tau) * q, starts)
        covered = footprint * (1.0 - clear)
        cosine = abs((normals * direction).sum(axis=1))
        numerator += covered * cosine
        denominator += cosine ** 2
        energy += footprint * (through - clear)
        opacity += covered
    # Least-squares area of a patch shared by all ray directions.
    area = (numerator / np.maximum(denominator, 1e-9)).astype(np.float32)
    return area, energy.sum(), opacity.sum()


def _patches(position, normal, shading, tangent, uv, half_uv, area, extent, width):
    tangent = tangent.copy()
    tangent -= normal * (normal * tangent).sum(axis=1)[:, None]
    axis = np.eye(3, dtype=np.float32)[np.argmin(abs(normal), axis=1)]
    fallback = unit(np.cross(normal, axis))
    tangent = np.where((length(tangent) > 1e-10)[:, None], unit(tangent), fallback)
    bitangent = unit(np.cross(tangent, normal))
    height = np.minimum(np.maximum(np.sqrt(area), 0.8 * length(extent)), 1.5 * width)
    dx = 0.5 * (area / np.maximum(height, 1e-9))[:, None] * bitangent
    dy = 0.5 * height[:, None] * tangent
    corners = np.asarray([[-1, -1], [1, -1], [1, 1], [-1, 1]], dtype=np.float32)
    result = np.empty((len(area), 4, 8), dtype=np.float32)
    result[:, :, :3] = (position[:, None, :] + dx[:, None, :] * corners[None, :, :1]
                        + dy[:, None, :] * corners[None, :, 1:])
    aligned = (shading * normal).sum(axis=1) > 0.95
    result[:, :, 3:6] = np.where(aligned[:, None], shading, normal)[:, None, :]
    result[:, :, 6:] = uv[:, None, :] + half_uv[:, None, :] * corners[None, :, :]
    base = np.arange(len(area), dtype=np.uint32)[:, None] * 4
    indices = base + np.array([[0, 1, 2, 0, 2, 3]], dtype=np.uint32)
    return result.reshape(-1, 8), indices.reshape(-1, 3)

def bake(vertices, faces, tau, width):
    """Return an optional reduced mesh, shared diffuse weight and grouping counts.

    Width is a nominal cell size in mesh units. Return None when the input has
    no suitable sheets or the representation would not reduce triangle count.
    """
    if not np.isfinite(width) or width <= 0 or not 0 <= tau <= 1:
        raise ValueError("Invalid sheet size or diffuse transmission")
    if (vertices.ndim != 2 or vertices.shape[1] != 8 or not np.isfinite(vertices).all()
            or faces.ndim != 2 or faces.shape[1] != 3 or faces.dtype.kind not in "iu"):
        raise ValueError("Expected finite position, normal, UV and triangle indices")
    if not len(faces):
        return None
    if faces.min() < 0 or faces.max() >= len(vertices):
        raise ValueError("Vertex index out of range")
    starts, ends = _ranges(faces)
    first_vertex = np.minimum.reduceat(faces.min(axis=1), starts)
    stop_vertex = np.maximum.reduceat(faces.max(axis=1), starts) + 1
    # Packed index buffers may omit vertices. Do not treat these as extra area.
    if (first_vertex[0] or stop_vertex[-1] != len(vertices)
            or np.any(stop_vertex[:-1] != first_vertex[1:])):
        return None
    lower = np.minimum.reduceat(vertices, first_vertex, axis=0)
    span = np.maximum.reduceat(vertices, first_vertex, axis=0) - lower
    small = length(span[:, :3]) <= width
    if not small.any():
        return None

    moments = _moments(vertices, faces, starts, ends)
    vectors = moments[:, 8:11]
    area = moments[:, 11]
    # Preserve folded, degenerate and oversized sheets.
    eligible = small & (length(vectors) > 0.7 * area) & (area > 1e-11)
    ids = np.flatnonzero(eligible)
    if not len(ids):
        return None

    bins = np.argmax(abs(vectors[ids] @ DIRECTIONS.T), axis=1)
    cell = np.floor(moments[ids, :3] / (width * 0.5))
    order = np.lexsort((bins, *cell.T))
    keys = np.column_stack((cell, bins))[order]
    ids = ids[order]
    group = np.r_[0, np.flatnonzero(np.any(keys[1:] != keys[:-1], axis=1)) + 1]
    counts = np.diff(np.r_[group, len(ids)])
    kept = np.repeat(~eligible, ends - starts)
    if 2 * len(group) + kept.sum() >= len(faces):
        return None

    sign = np.sign((vectors[ids] * DIRECTIONS[bins[order]]).sum(axis=1))
    weights = area[ids]
    total = _sum(weights, group)

    def mean(values):
        return _sum(values * weights[:, None], group) / total[:, None]

    anchors = ids[group]
    # Align opposite normals before averaging two-sided sheets, then restore
    # the anchor's orientation. The anchor also supplies a single UV island.
    ng = unit(_sum(vectors[ids] * sign[:, None], group)) * sign[group, None]
    shading = unit(mean(moments[ids, 3:6] * sign[:, None]) * sign[group, None])
    half_uv = span[anchors, 6:8] * 0.44
    uv_min = lower[anchors, 6:8]
    uv = np.clip(moments[anchors, 6:8], uv_min + half_uv, uv_min + span[anchors, 6:8] - half_uv)
    low = np.minimum.reduceat(lower[ids, :3], group, axis=0)
    high = np.maximum.reduceat(lower[ids, :3] + span[ids, :3], group, axis=0)
    projected, transmitted, covered = _fit(moments[ids, 15:], high - low, ng, group, counts, tau)
    if not np.all(projected > 0):
        return None
    patch, triangles = _patches(mean(moments[ids, :3]), ng, shading, moments[anchors, 12:15],
                                uv, half_uv, projected, high - low, width)

    # The material is shared by all patches and any unreduced geometry.
    remaining = moments[~eligible, 15:].sum(dtype=np.float64)
    weight = (transmitted + tau * remaining) / (covered + remaining)
    untouched = np.repeat(~eligible, stop_vertex - first_vertex)
    remap = np.cumsum(untouched, dtype=np.uint32)
    original = remap[faces[kept]] + np.uint32(len(patch) - 1)
    stats = dict(sheets=len(starts), reduced=len(ids), patches=len(group),
                 grouped=int(counts[counts > 1].sum()), original_triangles=int(kept.sum()))
    return (np.vstack((patch, vertices[untouched])), np.vstack((triangles, original)),
            float(np.clip(weight, 0, 1)), stats)


def select(models, view, height, fov_y, radius, width, pixels=None):
    """Choose a shared level per instance. A missing or zero budget keeps originals.

    Matrices are flattened in column-major order. This is a fixed-pose bake
    using distance to a bounding sphere, not a bound on silhouette error.
    """
    if pixels is None or pixels == 0:
        return np.zeros(len(models), dtype=bool)
    if (not np.isfinite([pixels, height, fov_y, radius, width]).all() or pixels < 0
            or width <= 0 or radius < 0 or height <= 0 or not 0 < fov_y < np.pi):
        raise ValueError("Invalid camera, radius or projection budget")
    camera = np.linalg.inv(np.reshape(view, (4, 4), order="F"))[:3, 3]
    distance = length(models[:, 12:15] - camera)
    linear = models.reshape(-1, 4, 4)[:, :3, :3]
    gram = linear @ linear.transpose(0, 2, 1)
    scale = np.sqrt(np.max(np.sum(abs(gram), axis=2), axis=1))
    near = distance - scale * radius
    focal = height * 0.5 / np.tan(fov_y * 0.5)
    return (near > 0) & (scale > 0) & (scale * focal * width <= near * pixels)
