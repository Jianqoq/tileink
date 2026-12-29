import math
import unittest

import numpy as np

from panorama import angles, map_pixels


class Panorama(unittest.TestCase):
    def test_poles_radiance_and_compression_undershoot(self):
        rgba = np.array([[[3, -1, 0, 1]], [[37, .25, 1, 1]]], dtype='f')
        np.testing.assert_array_equal(map_pixels(rgba), [[[37,.25,1]],[[3,0,0]]])
        for invalid in (np.zeros_like(rgba), rgba[..., :3], rgba * math.nan):
            with self.assertRaises(ValueError):
                map_pixels(invalid)

    def test_orientation_wrap_and_invalid_inputs(self):
        np.testing.assert_allclose(angles(-90, 450, 3), [1.5*math.pi, 0, math.pi/2])
        for bad in [(math.nan, 0, 1), (0, math.inf, 2), (0, 1, 0)]:
            with self.assertRaises(ValueError):
                angles(*bad)
