import csv
import os
import unittest
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest.mock import patch

import numpy as np

from direct_sweep import measure, pairs
from native_scenes import SCENES, SIZES


def rows(root, run):
    with (root/run/'results.csv').open(newline='') as f:
        return list(csv.DictReader(f))


class DirectLighting(unittest.TestCase):
    def test_measurement_pairs_keep_endpoints_distinct(self):
        self.assertEqual(list(pairs(None, True)), [[('dx12', 'fused'), ('vulkan', 'fused')]])
        for baseline, expected in [(None, ['integrated', 'deferred']),
                                   (Path('old'), ['previous', 'fused'])]:
            for api, comparison in zip(('dx12', 'vulkan'), pairs(baseline, False), strict=True):
                self.assertEqual(comparison, [(api, label) for label in expected])

    @patch('direct_sweep.run')
    def test_sweep_rejects_integrated_fallback(self, run):
        with TemporaryDirectory() as temp:
            d = Path(temp)
            (d/'dx12.csv').write_text('frames,spp\n4,1\n')
            (d/'dx12-1-passes.csv').write_text(
                'pass,mean_ms\nRaster visibility,1\nG-buffer resolve,2\n'
                'Ray transport,3\nRay display,4\n')
            with self.assertRaisesRegex(ValueError, 'unexpected submission'):
                measure('exe', d, d, 'dx12', 'deferred', 1, 4)
            self.assertEqual(run.call_args.kwargs['TRACE_DIRECT'], 'deferred')

    @unittest.skipUnless(os.getenv('TILEINK_DIRECT_RESULTS'), 'requires native lighting sweeps')
    def test_native_lighting(self):
        root = Path(os.environ['TILEINK_DIRECT_RESULTS'])
        for spp, heights in [(1, SIZES), (4, [1080])]:
            cases = {(f'{name}-{h}', api, mode) for name in SCENES for h in heights
                     for api in ('dx12', 'vulkan') for mode in ('integrated', 'deferred')}
            for r in rows(root, f'direct-{spp}'):
                cases.remove((r['scene'], r['api'], r['direct']))
                self.assertEqual(int(r['spp']), spp)
                self.assertEqual(int(r['width']), SIZES[int(r['height'])])
                self.assertEqual(float(r['direct_ms']) > 0 or r.get('fused') == 'True',
                                 r['direct'] == 'deferred')
                for field in ('rmse', 'peak_bytes', 'median', 'transport_ms', 'raster_ms'):
                    self.assertTrue(0 < float(r[field]) < float('inf'))
                self.assertLessEqual(float(r['pair_rmse']), 0 if spp == 1 else 1e-6)
                if spp == 1:
                    self.assertEqual(r['shifted_identical'], 'True')
                if 'shifted_rmse' in r:
                    self.assertLessEqual(float(r['shifted_rmse']), 1e-6)
                    self.assertEqual(int(r['shifted_outliers']), 0)
            self.assertFalse(cases)

    @unittest.skipUnless(os.getenv('TILEINK_DIRECT_RESULTS'), 'requires linear point-light images')
    def test_point_light_additivity(self):
        root = Path(os.environ['TILEINK_DIRECT_RESULTS'])
        measurements = rows(root, 'direct-lights')
        for api in ('dx12', 'vulkan'):
            shots = [r for r in measurements if r['api'] == api]
            self.assertEqual([r['mode'] for r in shots],
                             ['integrated', 'deferred', 'deferred', 'integrated'])
            for r in shots:
                if r['mode'] == 'deferred':
                    self.assertLess(float(r['rmse']), 1e-5)
                    self.assertAlmostEqual(float(r['energy']), 1., places=5)
            paths = [root/'direct-lights'/f'{api}-{key}.rgb' for key in ('reference', 'deferred')]
            a, b = (np.fromfile(path, '<f4') for path in paths)
            self.assertEqual(a.size, 1920*1080*3)
            self.assertGreater(a.mean(), 0)
            self.assertLess(np.abs(a-b).max(), 1e-5)

    @unittest.skipUnless(os.getenv('TILEINK_FUSED_RESULTS'), 'requires two Deferred builds')
    def test_fused_sweep(self):
        root = Path(os.environ['TILEINK_FUSED_RESULTS'])
        for spp, heights in [(1, SIZES), (4, [1080])]:
            data = rows(root, f'fused-{spp}')
            cases = {(f'{name}-{h}', api, mode) for name in SCENES for h in heights
                     for api in ('dx12', 'vulkan') for mode in ('previous', 'fused')}
            for r in data:
                cases.remove((r['scene'], r['api'], r['direct']))
                self.assertEqual(int(r['spp']), spp)
                self.assertEqual(r['fused'] == 'True', r['direct'] == 'fused')
                self.assertEqual(float(r['direct_ms']) > 0, r['direct'] == 'previous')
                self.assertLessEqual(float(r['pair_rmse']), 1e-6)
                self.assertLessEqual(float(r['shifted_rmse']), 1e-6)
                self.assertEqual(int(r['shifted_outliers']), 0)
            self.assertFalse(cases)

    @unittest.skipUnless(os.getenv('TILEINK_FUSED_RESULTS'), 'requires indirect and spot sweeps')
    def test_indirect_and_cluster_images(self):
        root = Path(os.environ['TILEINK_FUSED_RESULTS'])
        data = rows(root, 'final-signals')
        cases = {(name, api, case) for api in ('dx12', 'vulkan') for name in (*SCENES, 'spots')
                 for case in (('tree', 'cluster') if name == 'spots'
                              else ('raw', 'spatial'))}
        for r in data:
            cases.remove((r['scene'], r['api'], r['case']))
            self.assertEqual(r['fused'] == 'True', r['case'] != 'tree')
            self.assertEqual(int(r['spp']), 1)
            self.assertTrue(0 < float(r['rmse']) < float('inf'))
            self.assertTrue(.96 < float(r['energy']) < 1.04)
        self.assertFalse(cases)
        for api in ('dx12', 'vulkan'):
            by_case = {(r['scene'], r['case']): float(r['rmse']) for r in data if r['api'] == api}
            self.assertLess(by_case['spots', 'cluster'], by_case['spots', 'tree'])
            self.assertLess(sum(by_case[s, 'spatial'] for s in SCENES),
                            sum(by_case[s, 'raw'] for s in SCENES))

    @unittest.skipUnless(os.getenv('TILEINK_BACKEND_RESULTS'), 'requires paired backend captures')
    def test_fused_backend_coverage(self):
        path = Path(os.environ['TILEINK_BACKEND_RESULTS'])
        data = rows(path, 'final-backends')
        expected = {(f'{s}-{h}', api) for s in SCENES for h in SIZES for api in ('dx12', 'vulkan')}
        first = set()
        for a, b in zip(data[::2], data[1::2], strict=True):
            self.assertEqual(a['scene'], b['scene'])
            self.assertEqual(a['frames'], b['frames'])
            self.assertEqual([a['order'], b['order']], ['0', '1'])
            self.assertEqual(a['pair_rmse'], b['pair_rmse'])
            self.assertEqual(a['cycles_spp'], b['cycles_spp'])
            first.add(a['api'])
            for row in (a, b):
                expected.remove((row['scene'], row['api']))
                self.assertEqual(row['fused'], 'True')
                self.assertEqual(row['spp'], '1')
                for field in ('median', 'rmse', 'peak_bytes', 'transport_ms'):
                    self.assertTrue(0 < float(row[field]) < float('inf'))
        self.assertFalse(expected)
        self.assertEqual(first, {'dx12', 'vulkan'})
