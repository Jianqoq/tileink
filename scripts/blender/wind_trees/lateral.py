"""Second-order branches and individual extension shoots with nodes and scars."""

import numpy as np
from framework import TAU, frame_of, unit, sample


def branch_mesh(kind, rng, line, radius, sides, end, drop):
    # Openings rarely have a round cross-section. The compression side under
    # a live bough is built out, with a narrower ridge above the insertion.
    scale = {"Oak": 1.0, "Pine": 0.71, "Willow": 0.87}[kind]
    mature = radius > 0.017
    if mature:
        span = np.linalg.norm(np.diff(line, axis=0), axis=1).sum()
        line = sample(line, np.linspace(0.0, 1.0, min(174, max(len(line), int(span / 0.012)))))
        sides = max(sides, min(62, int(14 + radius * 790)))
    elif radius > 0.006:
        sides = max(sides, 10)
        line = sample(line, np.linspace(0.0, 1.0, max(len(line), 18)))
    tangent = unit(np.gradient(line, axis=0))
    a, b = frame_of(tangent)
    length = np.r_[0.0, np.cumsum(np.linalg.norm(np.diff(line, axis=0), axis=1))]
    t = length[:, None] / max(length[-1], 1.0e-6)
    n = len(t)
    phi = (np.arange(sides) / sides * TAU + rng.uniform(0, TAU))[None, :]
    radial = a[:, None, :] * np.cos(phi)[..., None] + b[:, None, :] * np.sin(phi)[..., None]
    diameter = radius * (end + (1.0 - end) * (1.0 - t) ** (0.77 if mature else 0.85))
    lobes = phi + 3.0 * t * 0.27
    base = 0.047 * np.sin(3 * lobes) + 0.036 * np.sin(5 * lobes + t * 4.01)
    lip = np.exp(-(((length[:, None] / radius - 1.25) / 1.82) ** 2))
    base += lip * (0.188 + np.maximum(0.0, -radial[:, :, 2]) * 0.39)
    if mature:
        # Secondary buds push the grain aside, with small relief ridges between.
        phase = rng.uniform(0, TAU)
        base += scale * (0.025 * np.cos(11 * lobes + phase) + 0.016 * np.cos(19 * phi + np.sin(t * 17)))
        for j in range(max(4, int(length[-1] * 6))):
            q = rng.uniform(0.091, 0.94)
            u = (length[:, None] - q * length[-1]) / radius
            v = 1.7 * np.sin((phi - j * 2.4 - phase) * 0.5)
            dist = ((u + 0.32 * v) / 0.55) ** 2 + (v / 0.473) ** 2
            base += 0.213 * np.exp(-dist) - 0.21 * np.exp(-dist * 3.67)
            base += 0.074 * np.exp(-(((u + 0.27) / 0.38) ** 2)) * np.exp(-v * v * 2.3)
    elif n > 6:
        base += 0.068 * np.maximum(0.0, np.cos(27.0 * t + np.sin(2.0 * phi))) ** 3
    ring = diameter * (1.0 + base)
    p = line[:, None, :] + radial * ring[..., None]
    # Each shoot ends in a real shared cap point at the last petiole.
    p = np.vstack((p.reshape(-1, 3), line[-1]))
    k = np.arange(sides * (n - 1))
    m = k + 1 - sides * ((k + 1) % sides == 0)
    f = np.stack((k, m, m + sides, k, m + sides, k + sides), 1).reshape(-1, 3)
    ix = np.arange((n - 1) * sides, n * sides)
    f = np.vstack((f, np.stack((ix, np.roll(ix, -1), ix * 0 + n * sides), 1)))
    # A full turn must be an integer texture period even on the thinnest
    # twig. Change the distance between axial samples as the shoot tapers.
    phase = rng.uniform()
    across = np.arange(sides + 1) / sides + phase
    mean_radius = 0.5 * (diameter[1:, 0] + diameter[:-1, 0])
    period = np.clip(2.0 * TAU * mean_radius, 0.075 if not mature else 0.167, 0.64)
    along = np.r_[0.0, np.cumsum(np.diff(length) / period)] + rng.uniform()
    assert np.isclose(across[-1] - across[0], 1.0)
    st = np.stack(np.meshgrid(across, along), -1).reshape(-1, 2)
    k = k + k // sides
    data = np.stack((k, k + 1, k + sides + 2, k, k + sides + 2, k + sides + 1), 1).reshape(-1, 3)
    # Preserve the very last ring on the end as well.
    row = st[-sides - 1 :]
    tip = (row[:-1] + row[1:]) * 0.5
    tip[:, 1] += ring[-1] * 0.62 / period[-1]
    cap = np.stack([row[:-1], row[1:], tip], axis=1)
    uv = np.concatenate((st[data], cap))
    drag = np.zeros(len(p), "f") if drop is None else np.r_[np.repeat(drop, sides), drop[-1]]
    return p.astype("f"), f.astype("i"), uv.astype("f"), drag.astype("f")
