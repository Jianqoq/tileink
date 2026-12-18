import csv
import os
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

import numpy as np

from benchmark import run
from native_budget import display, frame_metrics
from native_scenes import SCENES, SIZES


class NativeBudget(unittest.TestCase):
    def test_frame_timeline_counts_slow_frames_and_reports_host_gaps(self):
        with TemporaryDirectory() as folder:
            path = Path(folder)/'frames.csv'
            header = 'phase,frame,start_ms,wall_ms,gpu_ms,lighting_ms\n'
            rows = [
                'prefix,0,0,2100,12,10',
                *[f'prefix,{j},{2779+11*j},11,10,9' for j in range(1, 12)],
                'measure,12,2911,4,3,2',
                'measure,13,3050,4,3,2', 'measure,14,3054,13,12,11',
                'measure,15,3067,6,5,2',
            ]
            self.assertIsNone(frame_metrics(path, 4)['max_gpu_ms'])
            path.write_text(header+'\n'.join(rows))
            summary = frame_metrics(path, 4)
            self.assertEqual(summary, dict(first_wall_ms=2100, startup_ms=2911, max_gap_ms=135,
                                           max_gpu_ms=12, over_1_5x=2))
            replay = ['capture,0,3073,25,24,20']
            path.write_text(header+'\n'.join(rows+replay))
            self.assertEqual(frame_metrics(path, 4), summary)
            for invalid in [rows[:-1], rows + rows[:1], rows[:-1]+rows[-2:-1],
                            rows[:-1]+replay+rows[-1:],
                            rows[:-1]+['measure,15,3067,4,nan,2']]:
                path.write_text(header+'\n'.join(invalid))
                with self.assertRaises(ValueError):
                    frame_metrics(path, 4)

    @patch('benchmark.subprocess.run')
    def test_live_cache_survives_ephemeral_appdata_and_respects_overrides(self, launch):
        with patch.dict(os.environ, {'CARGO_TARGET_DIR': 'build'}, clear=True):
            for home in ('temp1', 'temp2'):
                os.environ['LOCALAPPDATA'] = home
                run('render', 'scene', 'live', 'out')
                self.assertEqual(launch.call_args.kwargs['env']['TILEINK_NATIVE_SHADER_CACHE_DIR'],
                                 str(Path('build')/'reference-shaders'))
            run('render', 'scene', 'bench', 'out')
            self.assertNotIn('TILEINK_NATIVE_SHADER_CACHE_DIR', launch.call_args.kwargs['env'])
            os.environ['TILEINK_NATIVE_SHADER_CACHE_DIR'] = 'custom'
            run('render', 'scene', 'live', 'out')
            self.assertEqual(launch.call_args.kwargs['env']['TILEINK_NATIVE_SHADER_CACHE_DIR'], 'custom')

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
        for height, current, medians in self.matched_timings('TILEINK_PARITY_RESULTS'):
            for api, times in medians.items():
                self.assertLess(times[1], times[0], (api, height, current))
            gap = np.abs(medians['dx12']/medians['vulkan'] - 1)
            self.assertLess(gap[1], gap[0], (height, current, gap))

    @unittest.skipUnless(os.getenv('TILEINK_ATRIUM_RESULTS'), 'requires paired live timelines')
    def test_atrium_reduces_roulette_gap_without_interrupting_the_stream(self):
        for height, current, medians in self.matched_timings('TILEINK_ATRIUM_RESULTS', 'atrium'):
            if current == 'roulette':
                self.assertLess(medians['dx12'][1], medians['dx12'][0])
                gap = np.abs(medians['dx12']/medians['vulkan'] - 1)
                self.assertLess(gap[1], gap[0], (height, gap))

    def matched_timings(self, variable, focus=None):
        with Path(os.environ[variable]).open(newline='') as f:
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
                            if focus == name:
                                self.assertGreaterEqual(float(row['startup_ms']), float(row['first_wall_ms']))
                                self.assertLess(float(row['max_gap_ms']), float(row['median']))
                                self.assertGreaterEqual(float(row['max_gpu_ms']), float(row['p99']))
                        if focus is None or focus == name:
                            times.append([float(lhs['median']), float(rhs['median'])])
                            if focus and api == 'vulkan':
                                self.assertEqual(int(rhs['over_1_5x']), 0, (height, current, rhs))
                    self.assertTrue(times)
                    medians[api] = np.mean(times, axis=0)
                yield height, current, medians
