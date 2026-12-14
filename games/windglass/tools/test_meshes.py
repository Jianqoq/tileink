"""Check that changing paint on a turned surface does not add geometry inside it."""
import unittest

from meshes import Shape


class TurnTests(unittest.TestCase):
    def test_bands_share_rings_without_interior_caps(self):
        shape = Shape()
        shape.turn(("cloth", "stripe", "cloth"), 0, 0, 0,
                   [(0, 3), (1, 2.5), (2, 2), (3, 1.5)], 8)
        cloth, _, end_indices = shape.parts["cloth"]
        stripe, normals, middle_indices = shape.parts["stripe"]
        self.assertSetEqual(set(stripe), {p for p in cloth if p[1] in (1, 2)})
        self.assertTrue(all(abs(n[1]) < 1 for n in normals))
        self.assertEqual(len(middle_indices), 8 * 6)
        self.assertEqual(len(end_indices), 2 * (8 * 6 + 6 * 3))

    def test_band_count_must_match_intervals(self):
        with self.assertRaises(ValueError):
            Shape().turn(("cloth",), 0, 0, 0, [(0, 3), (1, 2), (2, 1)])
