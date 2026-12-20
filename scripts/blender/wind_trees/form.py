"""Original, deterministic tree geometry. All lengths are metres.

Mesh builders run only during authoring. The foliage and twigs are not billboards.
"""

from dataclasses import dataclass
import numpy as np
from framework import TAU, UP, az, sample, unit, spline, Framework
from lateral import branch_mesh


@dataclass
class MeshData:
    vertices: np.ndarray
    triangles: np.ndarray
    uv: np.ndarray
    offset: np.ndarray
    axis: np.ndarray
    pendant: np.ndarray
    wood_slots: np.ndarray
    wood_faces: int
    wood_points: int
    tips: np.ndarray
    anchors: np.ndarray
    stats: dict


class Tree:
    def __init__(self, kind, seed=475, detail=1.0):
        self.kind = kind
        self.frame = Framework(kind, seed)
        self.skin_rng = np.random.default_rng([seed, 1127])
        self.rng = np.random.default_rng(seed)
        self.detail = detail
        self.wood = []
        self.leaf_batches = []
        self.slots = []
        self.stats = dict(kind=kind, seed=seed, stems=0, shoots=0)
        self.n_wood = 0
        self.join_pairs = []

    def bark(self, line, radius, sides, end=0.07, drop=None):
        p, f, uv, drag = branch_mesh(self.kind, self.skin_rng, line, radius, sides, end, drop)
        self.wood.append((p, f + self.n_wood, uv, drag))
        self.slots.append(np.full(len(f), int(radius < 0.009), "i"))
        self.n_wood += len(p)
        self.stats["stems"] += 1

    def stem(self, p, direction, length, radius, curve, sides, steps, jitter=0.066, end=0.065):
        # Growth first follows the bud, then turns to light or sags under accumulated weight.
        r = self.rng
        count = 5 if steps < 15 else 8
        t = np.linspace(0, 1, count)[:, None]
        d = unit(direction)
        wind = r.normal(0, jitter, (count, 3))
        wind[0] = 0
        pts = p + length * (d * t + curve * t**2 + wind * np.sqrt(t))
        line = spline(pts, steps)
        self.bark(line, radius, sides, end)
        return line

    def foliage(self, line, leaves, length, drop=None, start=0.12):
        # Phyllotaxis grows from the shoot, with a real petiole inside each blade.
        r = self.rng
        n = max(3, int(leaves * self.detail))
        t = np.linspace(start, 0.995, n) + r.uniform(-0.31 / n, 0.31 / n, n)
        t[-1] = 1.0
        p = sample(line, t)
        p[-1] = line[-1]
        tang = unit(sample(line, t + 0.013) - sample(line, np.maximum(0, t - 0.013)))
        phase = np.arange(n) * 2.399963 + r.uniform(0, TAU) + r.normal(0, 0.25, n)
        a = unit(np.cross(tang, np.where((np.abs(tang[:, 2]) > 0.88)[:, None], [1.0, 0.0, 0.0], UP)))
        b = np.cross(tang, a)
        lateral = np.cos(phase)[:, None] * a + np.sin(phase)[:, None] * b
        if self.kind == "Willow":
            d = unit(
                0.64 * lateral + r.uniform(0.36, 1.0, (n, 1)) * tang - UP * r.uniform(0.18, 0.56, (n, 1))
            )
        elif self.kind == "Pine":
            d = unit(lateral * (0.98 - 0.49 * t[:, None]) + tang * (0.24 + 0.75 * t[:, None]) + UP * 0.17)
            # Two needles per fascicle, spreading at different angles.
            d = unit(np.repeat(d, 2, axis=0) + r.normal(0, 0.12, (2 * n, 3)))
            p = np.repeat(p, 2, axis=0)
            n *= 2
        else:
            d = unit(
                0.81 * lateral + tang * r.uniform(0.19, 0.97, (n, 1)) + UP * r.uniform(-0.16, 0.38, (n, 1))
            )
            d[:, 2] *= r.uniform(0.30, 0.83, n)
            d = unit(d)
        sides = unit(np.cross(UP + r.normal(0, 0.26 if self.kind != "Pine" else 0.88, d.shape), d))
        lengths = length * r.uniform(0.75, 1.18, n)
        depths = np.zeros(n) if drop is None else np.interp(t, np.linspace(0, 1, len(drop)), drop)
        self.leaf_batches.append(np.column_stack((p, d, sides, lengths, depths)).astype("f"))
        self.stats["shoots"] += 1
        # Each last blade starts on the cap centre of its own woody shoot.
        self.join_pairs.append((self.n_wood - 1, n))

    def build(self):
        {"Oak": self.oak, "Willow": self.willow, "Pine": self.pine}[self.kind]()
        self.stats["members"] = len(self.frame.members)
        wood_pts = np.concatenate([w[0] for w in self.wood])
        wood_idx = np.concatenate([w[1] for w in self.wood])
        wood_uv = np.concatenate([w[2] for w in self.wood])
        wood_drop = np.concatenate([w[3] for w in self.wood])
        self.wood.clear()
        slots = np.concatenate(self.slots)
        self.slots.clear()
        blades = np.concatenate(self.leaf_batches)
        self.leaf_batches.clear()
        v, f, uv, off, axes, pendant, n = self.blades(blades)
        pairs = np.asarray(self.join_pairs, dtype=np.int32)
        pairs[:, 1] = len(wood_pts) + (np.cumsum(pairs[:, 1]) - 1) * n
        pos = np.vstack((wood_pts, v))
        faces = np.vstack((wood_idx, len(wood_pts) + f))
        assert np.array_equal(pos[pairs[:, 0]], pos[pairs[:, 1]])
        self.stats.update(
            leaves=len(blades),
            wood_triangles=len(wood_idx),
            leaf_triangles=len(f),
            vertices=len(pos),
            triangles=len(faces),
            height_m=round(float(pos[:, 2].max()), 3),
        )
        if self.kind == "Pine":
            self.stats["needle_pairs"] = len(blades) // 2
        return MeshData(
            pos,
            faces,
            np.concatenate((wood_uv, uv)),
            np.vstack((np.zeros_like(wood_pts), off)),
            np.vstack((np.zeros_like(wood_pts), axes)),
            np.concatenate((wood_drop, pendant)),
            slots,
            len(wood_idx),
            len(wood_pts),
            len(wood_pts) + np.arange(n - 1, len(v), n, dtype="i"),
            pairs,
            self.stats,
        )

    def oak(self):
        r = self.rng
        leaders = self.frame.oak()
        for j in range(17):
            parent = leaders[j % 5]
            u = 0.32 + 0.205 * (j // 5) + r.uniform(-0.028, 0.043)
            a = (3.23, 0.054, 1.57, 4.36, 5.59)[j % 5] + (-1) ** (j // 5) * r.uniform(0.41, 1.38)
            radius = parent.radius(u) * r.uniform(0.39, 0.65)
            reach = r.uniform(1.73, 2.53) * (0.89 if j % 5 in (0, 1, 3) else 1.07)
            d = az(a)
            shelf = self.frame.spread(
                parent, u, a, reach, radius, r.uniform(0.24, 0.86), 0.37, side=r.uniform(-0.27, 0.21)
            ).path
            for k in range(8):
                q = (k + r.uniform(0.36, 0.99)) / 8
                outward = az(a + (-1) ** k * r.uniform(0.36, 1.64))
                tip = self.stem(
                    sample(shelf, 0.11 + 0.89 * q),
                    outward + UP * r.uniform(0.12, 1.47),
                    r.uniform(0.91, 1.67) * (1.1 - 0.18 * q),
                    min(0.049, radius * (0.39 - 0.18 * q)),
                    UP * r.uniform(0.02, 0.41) + d * 0.16,
                    20,
                    16,
                    0.065,
                )
                for h in range(6):
                    loc = (h + r.uniform(0.33, 1.0)) / 6
                    u = az(a + h * 2.4 + r.uniform(-0.61, 0.61))
                    side = self.stem(
                        sample(tip, 0.12 + 0.88 * loc),
                        u * 0.81 + outward * 0.39 + UP * r.uniform(-0.63, 0.91),
                        r.uniform(0.48, 0.97),
                        r.uniform(0.007, 0.014),
                        UP * 0.39,
                        9,
                        9,
                        0.059,
                    )
                    for m in range(5):
                        sub = r.uniform(0.07, 0.21) + 0.194 * m
                        sprig = self.stem(
                            sample(side, sub),
                            az(a + m * 2.4 + h) * 0.88 + u * 0.37 + UP * r.uniform(-0.77, 0.85),
                            r.uniform(0.26, 0.53),
                            r.uniform(0.002, 0.0046),
                            UP * 0.33,
                            5,
                            6,
                            0.047,
                            0.24,
                        )
                        self.foliage(sprig, r.integers(7, 13), r.uniform(0.151, 0.197))

    def willow(self):
        r = self.rng
        leaders = self.frame.willow()
        for j in range(12):
            parent = leaders[j % 4]
            loc = 0.31 + 0.273 * (j // 4) + r.uniform(-0.048, 0.05)
            a = (3.29, 0.32, 1.82, 4.96)[j % 4] + (-1) ** (j // 4) * r.uniform(0.42, 1.32)
            d = az(a)
            central = self.frame.spread(
                parent,
                loc,
                a,
                r.uniform(1.27, 2.3),
                parent.radius(loc) * 0.55,
                r.uniform(0.72, 1.93),
                -0.78,
                side=r.uniform(-0.26, 0.24),
            ).path
            for k in range(6):
                q = (k + r.uniform(0.42, 1)) / 6
                u = az(a + (-1) ** k * r.uniform(0.42, 1.60))
                twig = self.stem(
                    sample(central, 0.18 + 0.82 * q),
                    u + UP * r.uniform(0.64, 1.82),
                    r.uniform(1.23, 1.97),
                    0.038 * (1.31 - q * 0.79),
                    0.22 * d - UP * r.uniform(0.22, 0.56),
                    16,
                    20,
                    0.043,
                )
                for h in range(5):
                    at = sample(twig, 0.23 + 0.77 * (h + r.uniform(0.24, 1)) / 5)
                    fan = unit(0.67 * az(a + h * 2.399 + r.uniform(-0.42, 0.42)) + 0.51 * u + d * 0.31)
                    arch = self.stem(
                        at,
                        fan + UP * r.uniform(0.16, 1.04),
                        r.uniform(0.57, 1.12),
                        0.009,
                        -UP * r.uniform(0.51, 0.82),
                        9,
                        12,
                        0.041,
                        0.24,
                    )
                    for m in range(4):
                        p = sample(arch, (m + r.uniform(0.38, 0.995)) / 4)
                        sideways = az(m * 2.41 + a + h)
                        length = min(p[2] - r.uniform(0.43, 0.81), r.uniform(1.27, 4.05))
                        length = min(max(length, 0.30), max(0.22, p[2] - 0.47))
                        n = max(9, int(length * 8))
                        z = np.linspace(0, 1, n)
                        w = z[:, None]
                        # A supple pendant does not follow a straight radial line.
                        tendon = (
                            p
                            + (sideways * 0.34 + fan * 0.26) * (1 - np.exp(-w * 6.0))
                            - UP * length * w**1.31
                            + w * 0.083 * np.sin(6 * w + h) * sideways
                            + w * w * r.normal(0, 0.072, (1, 3))
                            + np.sqrt(w) * r.normal(0, 0.014, (n, 3))
                        )
                        drag = np.maximum(0, p[2] - tendon[:, 2])
                        self.bark(tendon, r.uniform(0.0025, 0.0046), 7, 0.18, drop=drag)
                        self.foliage(tendon, int(8 + length * 16.2), r.uniform(0.136, 0.181), drag, 0.02)
                        if m in (0, 2):
                            self.foliage_side(arch, int(13 * self.detail), 0.164)

    def foliage_side(self, line, count, length):
        # A short leafy lateral at the arch.
        r = self.rng
        d = az(r.uniform(0, TAU))
        shoot = self.stem(
            sample(line, r.uniform(0.22, 0.95)), d - UP * 0.23, 0.48, 0.0029, -UP * 0.74, 5, 6, 0.036, 0.2
        )
        self.foliage(shoot, count, length)

    def pine(self):
        r = self.rng
        bole = self.frame.pine()
        trunk = bole.path
        for j in range(16):
            t = 0.471 + 0.0343 * j + r.uniform(-0.008, 0.006)
            start = r.uniform(0, TAU)
            count = r.integers(4, 8)
            for k in range(count):
                a = start + k * TAU / count + r.normal(0, 0.25)
                d = az(a)
                u = t + r.uniform(-0.009, 0.009)
                length = r.uniform(2.91, 4.11) * (1.03 - ((j + 3.0) / 19.8) ** 2.41)
                radius = 0.069 * (1.19 - 0.97 * (j / 16)) * (1.0 + 0.118 * np.sin(2.44 * k + 1.13 * j))
                if j < 8:
                    if r.random() < 0.16:
                        continue
                    arm = self.frame.spread(
                        bole, u, a, length, radius, r.uniform(-0.07, 0.54), 0.25, side=r.uniform(-0.12, 0.13)
                    ).path
                else:
                    arm = self.stem(
                        sample(trunk, u),
                        d + UP * (t - 0.61 + r.uniform(-0.18, 0.2)),
                        length,
                        radius,
                        UP * (0.16 + 0.25 * t),
                        22,
                        19,
                        0.034,
                    )
                for h in range(9):
                    q = (h + r.uniform(0.44, 1)) / 9
                    u = az(a + (-1) ** h * r.uniform(0.48, 1.62))
                    sub = self.stem(
                        sample(arm, 0.19 + 0.81 * q),
                        u + d * 0.23 + UP * r.uniform(-0.21, 0.41),
                        r.uniform(0.58, 1.04) * (0.77 + 0.19 * length - 0.35 * q),
                        0.013 * (1.26 - 0.72 * t),
                        UP * r.uniform(0.19, 0.48),
                        8,
                        8,
                        0.043,
                    )
                    for m in range(8):
                        shoot = self.stem(
                            sample(sub, 0.15 + 0.85 * (m + r.uniform(0.47, 1.0)) / 8),
                            0.72 * az(a + 2.4 * m) + u * 0.64 + UP * r.uniform(0.07, 0.8),
                            r.uniform(0.19, 0.46),
                            0.0033,
                            UP * r.uniform(0.16, 0.57),
                            5,
                            5,
                            0.029,
                            0.29,
                        )
                        self.foliage(shoot, r.integers(43, 63), r.uniform(0.081, 0.123), start=0.13)
        for j in range(18):
            point = sample(trunk, 0.935 + 0.065 * j / 18)
            shoot = self.stem(point, az(j * 2.4) * 0.37 + UP, 0.46, 0.004, UP * 0.24, 6, 7, 0.035)
            self.foliage(shoot, 31, 0.104)

    def blades(self, records):
        """Parametric longitudinal fold. The narrow first part is the petiole."""
        r = self.rng
        pine = self.kind == "Pine"
        oak = self.kind == "Oak"
        if pine:
            ts = [0.072, 0.324, 0.64, 0.91]
        elif oak:
            ts = np.r_[0.072, 0.142, np.linspace(0.17, 0.982, 32)]
        else:
            ts = [0.076, 0.143, 0.246, 0.36, 0.47, 0.61, 0.75, 0.87, 0.95]
        ribs = [-1.0, 1.0] if pine else [-1.0, 0.0, 1.0]
        c = len(ribs)
        s = len(ts)
        u = np.r_[0.0, np.tile(ribs, s), 0.0].astype("f")[None, :]
        t = np.r_[0.0, np.repeat(ts, c), 1.0].astype("f")[None, :]
        # The cross product of growth direction and transverse direction faces up.
        n = s * c + 2
        idx = []
        for j in range(1, c):
            idx.append((0, j, j + 1))
        for j in range(1, n - 1 - c):
            if (j - 1) % c != c - 1:
                idx.extend(((j, j + c, j + 1), (j + 1, j + c, j + c + 1)))
        for j in range(n - 1 - c, n - 2):
            idx.append((j, n - 1, j + 1))
        idx = np.asarray(idx, "i")
        m = len(records)
        p = np.empty((m, n, 3), "f")
        off = np.empty_like(p)
        ax = np.empty_like(p)
        xy = np.empty((m, n, 2), "f")
        for begin in range(0, m, 4096):
            sl = slice(begin, begin + 4096)
            part = records[sl]
            cnt = len(part)
            d = part[:, None, 3:6]
            side = part[:, None, 6:9]
            normal = np.cross(d, side)
            length = part[:, 9:10]

            def rnd(lo, hi):
                return r.uniform(lo, hi, (cnt, 1)).astype("f")

            if oak:
                x = np.clip((t - 0.135) / 0.866, 0.0, 1.0)
                lobes = np.cos((x * 4.87 + 0.07) * TAU + u * rnd(-0.59, 0.59))
                width = (
                    np.maximum(0.0, np.sin(np.pi * x)) ** 0.53
                    * (0.58 + 0.64 * x)
                    * (0.84 + 0.215 * lobes + 0.038 * np.sin(74 * x))
                )
                width = np.maximum(0.023, width) * rnd(0.202, 0.326)
                fold = 0.051 * u * u * width / 0.24 + rnd(0.039, 0.14) * np.sin(np.pi * t)
                twist = rnd(-0.12, 0.12) * (t - 0.25) * u
                sag = rnd(0.063, 0.287)
            elif pine:
                width = (0.99 - 0.43 * t) * rnd(0.011, 0.018)
                fold = rnd(-0.034, 0.058) * np.sin(np.pi * t)
                twist = 0.0024 * u
                sag = rnd(0.007, 0.18)
            else:
                width = np.maximum(
                    0.078, np.maximum(0.0, np.sin(np.pi * t)) ** 0.83 * (1.06 - 0.27 * t)
                ) * rnd(0.058, 0.113)
                fold = 0.024 * u * u + rnd(0.02, 0.11) * np.sin(np.pi * t)
                twist = rnd(-0.09, 0.09) * (t - 0.21) * u
                sag = rnd(0.08, 0.42)
            along = (u * width + rnd(-0.11, 0.11) * t * t) * length
            height = (fold + twist) * length
            rel = d * (length * t)[..., None] + side * along[..., None] + normal * height[..., None]
            rel[:, :, 2] -= t * t * sag * length
            rel[:, 0] = 0.0
            off[sl] = rel
            p[sl] = rel + part[:, None, :3]
            ax[sl] = unit(side + rnd(-1.4, 1.4)[..., None] * d)
            # A 4 x 3 pigment atlas. UV edges never sample another variety.
            tile = r.integers(0, 12, (cnt, 1))
            xy[sl, :, 0] = (tile % 4 + 0.5 + 0.48 * u) / 4.0
            xy[sl, :, 1] = (tile // 4 + 0.016 + 0.968 * t) / 3.0
        f = (n * np.arange(m, dtype="i")[:, None, None] + idx).reshape(-1, 3)
        uv = xy.reshape(-1, 2)[f]
        return (
            p.reshape(-1, 3),
            f,
            uv,
            off.reshape(-1, 3),
            ax.reshape(-1, 3),
            np.repeat(records[:, 10], n),
            n,
        )
