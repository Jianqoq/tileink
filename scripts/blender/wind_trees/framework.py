"""Branch architecture, root flares and primary unions in local metres.

The heavy limbs form the same continuous skin as the bole. Smaller branch
systems are separate meshes, grown on each of these load-bearing members.
"""

from dataclasses import dataclass
import numpy as np

TAU = 2 * np.pi
UP = np.array([0.0, 0.0, 1.0])


def unit(v):
    return v / np.maximum(1.0e-12, np.linalg.norm(v, axis=-1, keepdims=True))


def az(a):
    return np.stack((np.cos(a), np.sin(a), np.zeros_like(a)), axis=-1)


def sample(line, t):
    k = np.clip(np.asarray(t), 0.0, 1.0) * (len(line) - 1)
    j = np.minimum(k.astype(int), len(line) - 2)
    return line[j] + (line[j + 1] - line[j]) * np.expand_dims(k - j, -1)


def spline(points, count):
    line = np.asarray(points, "f8")
    p = np.concatenate((2 * line[:1] - line[1:2], line, 2 * line[-1:] - line[-2:-1]))
    t = np.linspace(0, len(line) - 1.0000001, count)
    k = t.astype(int)
    u = (t - k)[:, None]
    a, b, c, d = (p[k + i] for i in range(4))
    return b + 0.5 * u * ((c - a) + u * (2 * a - 5 * b + 4 * c - d + u * (-a + 3 * b - 3 * c + d)))


def frame_of(tangent):
    """Transport a cross section along a limb without sudden UV rotations."""
    axis = np.eye(3)[np.argmin(np.abs(tangent[0]))]
    n = np.empty_like(tangent)
    for j, z in enumerate(tangent):
        axis = axis - np.dot(axis, z) * z
        axis /= max(np.linalg.norm(axis), 1.0e-10)
        n[j] = axis
    return n, np.cross(tangent, n)


@dataclass
class Member:
    path: np.ndarray
    radii: np.ndarray
    role: str
    phase: float
    parent_radius: float
    parent_direction: np.ndarray

    def point(self, t):
        return sample(self.path, t)

    def radius(self, t):
        return float(np.interp(t, np.linspace(0, 1, len(self.radii)), self.radii))

    def tangent(self, t):
        return unit(self.point(t + 0.02) - self.point(t - 0.02))


class Framework:
    def __init__(self, kind, seed):
        self.kind = kind
        self.rng = np.random.default_rng([seed, 2783])
        self.members = []

    def add(self, controls, radii, role, parent=None, t=0.0, n=72):
        path = spline(controls, n)
        r = spline(np.array(radii)[:, None], n)[:, 0]
        lim = np.maximum(min(radii) * 0.7, r)
        member = Member(
            path,
            lim,
            role,
            self.rng.uniform(0, TAU),
            0.0 if parent is None else parent.radius(t),
            UP if parent is None else parent.tangent(t),
        )
        self.members.append(member)
        return member

    def root_fan(self, bole, diameter, num):
        """Counterforts extend upward on the trunk and fork below the turf."""
        rnd = self.rng
        offset = rnd.random() * TAU
        for j in range(num):
            a = offset + (j + rnd.uniform(-0.29, 0.28)) * TAU / num
            d = az(a)
            e = az(a + rnd.uniform(-0.42, 0.42))
            s = diameter * rnd.uniform(0.72, 1.29)
            dist = 0.63 + rnd.random() * 0.63 + 0.77 * s
            level = rnd.uniform(0.37, 0.83) * s
            base = np.array([0.0, 0.0, level])
            near = d * 0.56 * s + UP * 0.087
            mid = e * (dist * 0.55) + UP * rnd.uniform(-0.035, 0.009)
            end = az(a + rnd.uniform(-0.32, 0.32)) * dist - UP * 0.27
            r = s * rnd.uniform(0.092, 0.172)
            root = self.add(
                [
                    base,
                    d * 0.29 * s + UP * (0.16 + 0.24 * level),
                    near,
                    mid,
                    0.37 * mid + 0.63 * end + UP * 0.104,
                    end,
                ],
                [r * 0.76, r * 1.21, r, r * 0.62, r * 0.32, r * 0.15],
                "root",
                bole,
                0.05,
                60,
            )
            if j % 3:
                t = rnd.uniform(0.48, 0.68)
                p = root.point(t)
                twig = az(a + rnd.choice([-1, 1]) * rnd.uniform(0.45, 1.1))
                self.add(
                    [p, p + twig * 0.21 - UP * 0.035, p + twig * 0.57 - UP * 0.21],
                    [r * 0.51, r * 0.28, 0.014],
                    "root",
                    root,
                    t,
                    26,
                )

    def spread(self, parent, t, angle, length, thick, rise, upturn, role="limb", side=0.18):
        rnd = self.rng
        d = az(angle)
        e = az(angle + np.pi / 2.0)
        u = np.linspace(0, 1, 9)[:, None]
        # Large limbs change direction at a sequence of old extension buds.
        change = rnd.normal(0.0, [0.139, 0.15], (8, 2))
        turn = np.cumsum(change, axis=0)
        grade = rise + upturn * (2 * np.arange(8) / 7 - 1)
        dirs = unit(d + e * (side + turn[:, 0:1]) + UP * (grade[:, None] + turn[:, 1:2]))
        leg = rnd.uniform(0.78, 1.22, 8)
        leg[0] = max(leg[0], parent.radius(t) * 8 / length)
        ctr = parent.point(t) + np.vstack(
            [np.zeros(3), np.cumsum(dirs * (leg / leg.sum() * length)[:, None], 0)]
        )
        tip = max(0.021, thick * rnd.uniform(0.124, 0.206))
        spread = tip + (thick - tip) * (1.0 - u[:, 0]) ** 0.79
        spread *= rnd.uniform(0.958, 1.064, len(spread))
        return self.add(ctr, spread, role, parent, t, n=100)

    def oak(self):
        # A short, stout bole divides into unequal leaders. The lowest western
        # bough reaches sideways before turning up toward an opening in the crown.
        bole = self.add(
            [
                (0, 0, -0.46),
                (0.016, 0, -0.037),
                (0.05, 0.019, 0.41),
                (0.09, 0.055, 0.98),
                (0.068, 0.016, 1.48),
                (0.125, 0.024, 1.99),
                (0.188, 0.047, 2.46),
                (0.36, 0.088, 2.97),
                (0.57, 0.215, 3.66),
                (0.71, 0.19, 4.12),
            ],
            [0.807, 0.683, 0.574, 0.506, 0.491, 0.535, 0.471, 0.365, 0.262, 0.141],
            "trunk",
            n=173,
        )
        self.root_fan(bole, 1.06, 9)
        leaders = []
        bases = [
            (
                0.5,
                [
                    (-0.27, 0.03, 2.33),
                    (-0.68, 0.074, 2.78),
                    (-0.99, 0.035, 3.19),
                    (-1.34, 0.18, 3.96),
                    (-1.56, 0.24, 4.53),
                    (-1.91, 0.44, 5.14),
                    (-1.95, 0.47, 5.94),
                ],
                [0.39, 0.365, 0.303, 0.286, 0.228, 0.185, 0.129, 0.063],
            ),
            (
                0.583,
                [
                    (0.57, -0.18, 2.57),
                    (1.02, -0.28, 2.91),
                    (1.65, -0.23, 3.17),
                    (2.21, -0.41, 3.64),
                    (2.82, -0.31, 3.89),
                    (3.26, -0.48, 4.39),
                    (3.51, -0.46, 4.97),
                ],
                [0.34, 0.293, 0.247, 0.205, 0.164, 0.128, 0.092, 0.045],
            ),
            (
                0.661,
                [
                    (0.09, 0.42, 3.12),
                    (-0.07, 0.68, 3.74),
                    (0.13, 0.89, 4.26),
                    (0.18, 1.16, 5.23),
                    (0.07, 1.34, 5.85),
                    (0.17, 1.26, 6.92),
                    (-0.125, 1.34, 7.58),
                ],
                [0.311, 0.278, 0.224, 0.193, 0.154, 0.112, 0.079, 0.034],
            ),
            (
                0.558,
                [
                    (-0.08, -0.43, 2.66),
                    (-0.27, -0.91, 3.04),
                    (-0.54, -1.29, 3.77),
                    (-0.76, -1.96, 4.22),
                    (-0.7, -2.29, 4.89),
                    (-0.86, -2.57, 5.34),
                    (-0.77, -2.71, 5.85),
                ],
                [0.272, 0.25, 0.211, 0.179, 0.141, 0.111, 0.083, 0.049],
            ),
            (
                0.828,
                [
                    (0.8, 0.092, 3.96),
                    (0.88, -0.14, 4.64),
                    (1.32, -0.13, 5.28),
                    (1.4, -0.28, 5.97),
                    (1.72, -0.53, 6.51),
                    (1.63, -0.46, 7.32),
                    (1.73, -0.47, 7.94),
                ],
                [0.25, 0.224, 0.185, 0.157, 0.132, 0.091, 0.065, 0.036],
            ),
        ]
        for t, pts, radii in bases:
            pts = np.asarray(pts) + self.rng.normal(0, 0.098, (7, 3)) * np.linspace(0.28, 1, 7)[:, None]
            leaders.append(self.add([bole.point(t), *pts], radii, "leader", bole, t, 114))
        # A surviving stub and a smaller healed socket below the first fork.
        self.stub(bole, 0.421, -0.89, 0.119, 0.286, 0.33)
        self.stub(bole, 0.303, 3.58, 0.076, 0.084, 0.27)
        self.stub(leaders[0], 0.446, 3.4, 0.093, 0.29, 0.51)
        self.stub(leaders[1], 0.56, -0.94, 0.065, 0.18, 0.29)
        return leaders

    def stub(self, base, t, a, r, length, slope):
        start = base.point(t)
        tangent = base.tangent(t)
        d = unit(az(a) + UP * slope)
        d = unit(d - tangent * np.dot(tangent, d) * 0.76)
        # Advance in metres from the parent centre, then curve only the
        # exposed wood. A uniform Catmull-Rom through a very short last
        # segment can reverse the tip and put the fracture on the root.
        parent_radius = base.radius(t)
        axis = unit(d + UP * slope * 0.31)
        tip = unit(axis + UP * 0.175 + az(a + 1.57) * 0.091)
        arc = np.r_[
            np.linspace(0.0, parent_radius, 27, endpoint=False), parent_radius + np.linspace(0.0, length, 38)
        ]
        along = np.maximum(0.0, arc - parent_radius)
        u = np.clip(along / length, 0.0, 1.0)
        path = (
            start
            + np.minimum(arc, parent_radius)[:, None] * d
            + along[:, None] * (axis + 0.5 * u[:, None] * (tip - axis))
        )
        wall = np.maximum(parent_radius - arc, 0.0) / max(parent_radius, 0.01)
        radius = r * (0.658 + 0.245 * (1.0 - u) ** 1.3 + 0.367 * np.exp(-np.square(u / 0.265)) + 0.142 * wall)
        phase = self.rng.uniform(0, TAU)
        member = Member(path, radius, "scar", phase, parent_radius, tangent)
        chord = unit(path[-1] - path[0])
        assert np.min(np.diff(path, axis=0) @ chord) > 0.0 and member.tangent(0.97) @ chord > 0.83
        self.members.append(member)

    def pine(self):
        bole = self.add(
            [
                (0, 0, -0.41),
                (0.02, 0, -0.04),
                (0.031, 0.01, 0.44),
                (0.045, 0.033, 1.2),
                (0.138, 0.028, 2.35),
                (0.194, 0.012, 3.25),
                (0.137, 0.055, 4.94),
                (0.026, 0.13, 6.17),
                (-0.062, 0.235, 7.54),
                (-0.155, 0.246, 8.8),
                (-0.263, 0.35, 10.17),
                (-0.259, 0.54, 11.46),
            ],
            [0.511, 0.405, 0.338, 0.31, 0.294, 0.289, 0.25, 0.224, 0.192, 0.164, 0.117, 0.041],
            "trunk",
            n=273,
        )
        self.root_fan(bole, 0.663, 9)
        for t, a, r, length, slope in [
            (0.288, -1.19, 0.048, 0.074, 0.17),
            (0.291, 2.3, 0.036, 0.112, -0.14),
            (0.373, 3.14, 0.082, 0.31, -0.1),
            (0.378, 1.39, 0.069, 0.28, 0.14),
            (0.394, -0.768, 0.062, 0.261, 0.27),
            (0.431, 0.074, 0.083, 0.614, -0.07),
            (0.469, -2, 0.047, 0.18, 0.1),
            (0.491, 2.47, 0.055, 0.259, 0.23),
        ]:
            self.stub(bole, t, a, r, length, slope)
        return bole

    def willow(self):
        bole = self.add(
            [
                (0, 0, -0.4),
                (0.029, 0, -0.04),
                (0.071, 0.019, 0.48),
                (0.195, 0.069, 1.18),
                (0.38, 0.103, 1.67),
                (0.43, 0.063, 2.34),
                (0.313, 0.032, 3.19),
                (0.444, 0.109, 3.77),
            ],
            [0.621, 0.551, 0.462, 0.433, 0.461, 0.346, 0.237, 0.081],
            "trunk",
            n=135,
        )
        self.root_fan(bole, 0.844, 9)
        leaders = []
        for t, a, r, length, rise, turn in [
            (0.436, 3.29, 0.288, 3.64, 1.15, -0.81),
            (0.544, 0.32, 0.301, 4.01, 1.37, -0.76),
            (0.591, 1.82, 0.214, 3.17, 1.32, -0.71),
            (0.719, 4.96, 0.217, 3.31, 1.52, -0.79),
        ]:
            leaders.append(self.spread(bole, t, a, length, r, rise, turn, "leader", 0.0))
        self.stub(bole, 0.332, -1.59, 0.077, 0.104, 0.03)
        return leaders
