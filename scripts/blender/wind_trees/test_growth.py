"""Focused geometric checks. Only NumPy is required, with no Blender session."""

import numpy as np
from framework import Framework, unit
from junction import chart_edges, seam_distance
from lateral import branch_mesh


def check_broken_wood():
    stumps = 0
    for kind in ("Oak", "Pine", "Willow"):
        for seed in (0, 741, 772, 803, 999999):
            frame = Framework(kind, seed)
            getattr(frame, kind.lower())()
            for m in frame.members:
                if m.role != "scar":
                    continue
                # Every centreline segment must move towards the break.
                # A reversed cap normal projects end grain over living bark.
                d = unit(m.path[-1] - m.path[0])
                projection = (m.path - m.path[-1]) @ m.tangent(0.97)
                assert np.all(np.diff(m.path, axis=0) @ d > 0.0)
                assert np.max(projection[:-1]) < 0.0
                assert np.isfinite(m.radii).all() and min(m.radii) > 0.0
                assert m.tangent(0.97) @ d > 0.83
                stumps += 1
    assert stumps
    print("Outward breaks", stumps)


def check_collars():
    # Two arms can be close in space without sharing an edge. A seam must
    # include the opposite vertex of each affected triangle and no other arm.
    p = np.array([[0, 0, 0], [0.003, 0, 0], [0, 0.002, 0], [0.003, 0.002, 0], [0.002, 0, 0.002]], "f")
    tri = np.array([[0, 1, 2], [1, 3, 2]], "i")
    edges = np.array([[0, 1], [0, 2], [1, 2], [2, 3], [3, 1]], "i")
    ids = np.array([1, 2, 2, 2, 8])
    tex = np.array([[0.985, 0.1], [0.015, 0.101], [0.011, 0.1], [0.032, 0.113], [0, 0]], "f")
    border = chart_edges(tri, ids, tex)
    np.testing.assert_array_equal(border, [0, 1, 2])
    dist = seam_distance(p, edges, border, 0.15)
    np.testing.assert_allclose(dist, [0.0, 0.0, 0.0, 0.002, 0.15], atol=1.0e-6)
    # A legal texture wrap requires no replacement at all.
    assert len(chart_edges(tri, np.zeros_like(ids), tex)) == 0
    tex[0, 0] = 0.415
    np.testing.assert_array_equal(chart_edges(tri, np.zeros_like(ids), tex), [0, 1, 2])
    print("Connected band, wrap and same-chart fold verified")


def check_twigs():
    axis = np.array([[0.0, 0.0, 0.0], [0.0, 0.0, 0.068], [0.007, 0.025, 0.14], [0.03, 0.04, 0.178]])
    for k in ("Oak", "Pine", "Willow"):
        for r in (0.0032, 0.013, 0.031):
            p, f, uv, _ = branch_mesh(k, np.random.default_rng(892), axis, r, 9, 0.16, None)
            idx = f.ravel()
            st = uv.reshape(-1, 2)
            assert np.isfinite(st).all()
            # The final centre of a twig's minute exposed cap has no
            # longitudinal tangent. Compare every side-wall seam.
            table = np.zeros((len(p), 2), "f")
            table[idx] = st
            diff = st - table[idx]
            np.testing.assert_allclose((diff - np.rint(diff))[idx != len(p) - 1], 0.0, atol=2.0e-6)
    print("Periodic stem texture coordinates verified")


if __name__ == "__main__":
    with np.errstate(invalid="raise", divide="raise"):
        check_broken_wood()
        check_collars()
        check_twigs()
