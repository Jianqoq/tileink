import csv
import os
from pathlib import Path
import unittest

import numpy as np

from native_budget import display
from native_scenes import SCENES, SIZES


class NativeBudget(unittest.TestCase):
    def test_display_is_bounded_and_monotone_across_black_and_hdr(self):
        linear = np.array([-1., 0., .001, .01, .18, 1., 2., 65504., 1e6], dtype=np.float32)
        mapped = display(linear)
        self.assertTrue(np.all(np.diff(mapped) >= 0))
        np.testing.assert_allclose(mapped[:2], 0)
        np.testing.assert_allclose(mapped[-2:], 1, atol=1e-6)
        self.assertAlmostEqual(float(mapped[4]), .55346, places=4)

    @unittest.skipUnless(os.getenv('TILEINK_BUDGET_RESULTS'), 'requires paired native captures')
    def test_full_depth_is_equivalent_and_roulette_preserves_mean_energy(self):
        with Path(os.environ['TILEINK_BUDGET_RESULTS']).open(newline='') as f:
            rows = list(csv.DictReader(f))
        for scene in SCENES:
            for height in (1080, 1440):
                for api in ('dx12', 'vulkan'):
                    for depth in (4, 6):
                        matched = [r for r in rows if (r['scene'], int(r['height']), r['api'],
                                                       int(r['bounces'])) == (scene, height, api, depth)]
                        self.assertCountEqual([r['mode'] for r in matched], ['before','full','roulette'])
                        before, full, stochastic = sorted(matched, key=lambda r: r['mode'])
                        for r in matched:
                            self.assertEqual(int(r['width']), SIZES[height])
                            self.assertEqual((r['fused'], r['spp']), ('True', '1'))
                            self.assertGreaterEqual(int(r['cycles_spp']), 512)
                            self.assertEqual(int(r['frames']) % 4, 0)
                            for field in ('fps', 'median', 'p95', 'peak_bytes', 'transport_ms',
                                          'rmse', 'mae', 'display_mae', 'display_p99'):
                                self.assertTrue(0 < float(r[field]) < float('inf'))
                        for pose in ('delta_a', 'delta_b'):
                            self.assertLess(float(full[pose]), 1e-6)
                            self.assertGreater(float(stochastic[pose]), 0.)
                        # Compare to matched pre-change output. Cycles itself is noisy.
                        for field, limit in [('energy', .005), ('rmse', .05)]:
                            ratio = float(stochastic[field])/float(before[field])
                            self.assertLess(abs(ratio-1), limit, (scene, api, height, depth, field))
        self.assertEqual(len(rows), len(SCENES)*2*2*2*3)

    @unittest.skipUnless(os.getenv('TILEINK_PARITY_RESULTS'), 'requires matched backend captures')
    def test_same_profile_keeps_both_cameras_and_reduces_dx12_gap(self):
        with Path(os.environ['TILEINK_PARITY_RESULTS']).open(newline='') as f:
            rows = list(csv.DictReader(f))
        by_key = {(r['scene'], int(r['height']), r['api'], r['mode']): r for r in rows}
        self.assertEqual(len(by_key), len(rows))
        self.assertEqual(len(rows), len(SCENES)*2*2*4)
        for height in (1080, 1440):
            for prior, current in [('before', 'full'), ('before-roulette', 'roulette')]:
                medians = {}
                for api in ('dx12', 'vulkan'):
                    times = []
                    for name in SCENES:
                        lhs, rhs = [by_key[name, height, api, m] for m in (prior, current)]
                        self.assertEqual((int(rhs['width']), rhs['spp'], rhs['bounces']),
                                         (SIZES[height], '1', '6'))
                        self.assertEqual(rhs['fused'], 'True')
                        self.assertGreaterEqual(int(rhs['cycles_spp']), 512)
                        for field in ('width', 'cycles_spp', 'spp', 'frames', 'bounces', 'fused',
                                      'rmse', 'mae', 'energy', 'display_mae', 'display_p99'):
                            self.assertEqual(lhs[field], rhs[field], (name, height, api, current, field))
                        for pose in ('a', 'b'):
                            self.assertEqual(int(rhs['changed_'+pose]), 0)
                            self.assertEqual(float(rhs['delta_'+pose]), 0.)
                        for row in (lhs, rhs):
                            for field in ('fps', 'median', 'p95', 'peak_bytes', 'transport_ms', 'rmse'):
                                self.assertTrue(0 < float(row[field]) < float('inf'))
                        times.append([float(lhs['median']), float(rhs['median'])])
                    medians[api] = np.mean(times, axis=0)
                    self.assertLess(medians[api][1], medians[api][0], (api, height, current))
                gap = np.abs(medians['dx12']/medians['vulkan'] - 1)
                self.assertLess(gap[1], gap[0], (height, current, gap))
