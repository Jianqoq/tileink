import os
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

import numpy as np

from benchmark import run
from native_budget import display, frame_metrics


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
