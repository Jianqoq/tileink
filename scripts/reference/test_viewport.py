import filecmp
import os
import unittest
from pathlib import Path
from tempfile import TemporaryDirectory

import numpy as np

from viewport_review import delta, indexed, load


class Viewport(unittest.TestCase):
    def test_incomplete_or_duplicate_sweep(self):
        row = dict(scene='car-1080', api='dx12', spp='1', mode='hybrid',
                   median=1, p95=2, p99=3, fps=999, peak_bytes=123,
                   energy=1, rmse=.1, transport_ms=.8)
        with self.assertRaisesRegex(ValueError, 'missing'):
            indexed([row], 'hybrid')
        with self.assertRaisesRegex(ValueError, 'duplicate'):
            indexed([row, row], 'hybrid')
        with self.assertRaisesRegex(ValueError, 'transport'):
            indexed([row], 'path')
        with self.assertRaisesRegex(ValueError, 'rmse'):
            indexed([dict(row, rmse='nan')], 'hybrid')

    def test_pixel_delta_counts_pixels_and_rejects_bad_input(self):
        with TemporaryDirectory() as tmp:
            paths = [Path(tmp)/name for name in ('a', 'b')]
            np.zeros(6, '<f4').tofile(paths[0])
            np.array([1, 1, 1, 0, 0, 0], '<f4').tofile(paths[1])
            self.assertEqual(delta(paths, 2), (.5**.5, 1))
            np.full(6, np.inf, '<f4').tofile(paths[1])
            with self.assertRaisesRegex(ValueError, 'nonfinite'):
                delta(paths, 2)
            paths[1].write_bytes(b'')
            with self.assertRaisesRegex(ValueError, 'truncated'):
                delta(paths, 2)

    @unittest.skipUnless(os.getenv('TILEINK_VIEWPORT_RESULTS'), 'requires paired live runs')
    def test_native_frames_and_passes(self):
        root = Path(os.environ['TILEINK_VIEWPORT_RESULTS'])
        for case in ('hybrid', 'path', 'pan'):
            before = load(root, case, 'before')
            after = load(root, case, 'final')
            for (scene, api, spp), new in after.items():
                old = before[scene, api, spp]
                self.assertEqual(old['frames'], new['frames'])
                self.assertEqual(old['cycles_spp'], new['cycles_spp'])
                self.assertGreater(float(old['visibility_ms']), 0)
                self.assertEqual(float(new['visibility_ms']), 0)
                self.assertEqual(int(new['verified_frames']), 2 if case == 'pan' else 1)
                for field, label in [('raster_ms', 'Raster visibility'),
                                     ('resolve_ms', 'G-buffer resolve')]:
                    self.assertEqual(label in new['initial_passes'], case != 'path')
                    self.assertEqual(float(new[field]) > 0, case == 'pan')
                if case == 'path':
                    files = [root/f'path-{phase}'/scene/f'{api}-{spp}-0.rgb'
                             for phase in ('before', 'after')]
                    self.assertTrue(filecmp.cmp(*files, shallow=False))
