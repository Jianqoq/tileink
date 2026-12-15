import unittest
import numpy as np

from image_quality import assess, failures, region, perf


class QualityTests(unittest.TestCase):
    def setUp(self):
        self.ref = np.zeros((4, 64, 96, 4), dtype=np.uint8)
        for i, frame in enumerate(self.ref):
            frame[18:50, 20+2*i:46+2*i, :3] = 200
            frame[:, :, 3] = 255

    def test_motion_is_measured_against_a_moving_reference(self):
        result = assess(self.ref, self.ref)
        for k in ['mae', 'ghost', 'flicker', 'motion', 'missing_edges']:
            self.assertEqual(result[k], 0)
        trail = self.ref.copy()
        trail[1:] = ((self.ref[1:].astype(int) + self.ref[:-1]) // 2)
        self.assertGreater(assess(trail, self.ref)['ghost'], 1)

    def test_lost_building_and_strobe(self):
        lost = self.ref.copy()
        lost[:, :, :, :3] = 0
        self.assertGreater(assess(lost, self.ref)['missing_edges'], 0.9)
        strobe = self.ref.copy()
        strobe[::2, :, :, :3] += 32
        self.assertGreater(assess(strobe, self.ref)['flicker'], 5)
        with self.assertRaises(ValueError):
            region(self.ref, [12, 5, 100, 20])

    def test_hard_limits_and_performance_regression(self):
        samples = [{'gpu': i, 'vram': 1048576, 'wall': 120} for i in (3, 4, 90)]
        self.assertEqual(perf(samples)['gpu_ms'], 4)
        with self.assertRaises(ValueError):
            perf([{'gpu': None}])
        self.assertEqual(len(failures({'fps': 90, 'gpu_ms': 8}, {'fps': 100, 'gpu_ms': 7},
                                      {'fps': -0.03, 'gpu_ms': 0.05})), 2)
        with self.assertRaises(ValueError):
            failures({}, {}, {'missing': 1})


if __name__ == '__main__':
    unittest.main()
