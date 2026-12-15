"""Verify optical continuity on the generated glTF before rendering."""
import math
import unittest
from optics import Shape, lens


class LensMesh(unittest.TestCase):
    def test_two_radii_share_continuous_outward_normals(self):
        for r in [1.42, 0.96]:
            mesh = Shape()
            lens(mesh, "Glass", r)
            points, normals, indices = mesh.parts["Glass"]
            self.assertGreater(len(indices), 0)
            for p, n in zip(points, normals, strict=True):
                self.assertAlmostEqual(math.dist(p, [r*x for x in n]), 0., places=6)
                self.assertAlmostEqual(math.hypot(*n), 1., places=6)


if __name__ == "__main__":
    unittest.main()
