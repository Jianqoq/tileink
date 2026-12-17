"""Optional regression tests over the native GPU output of benchmark.py.

Set TILEINK_REFERENCE_RESULTS to the directory containing results.csv.
The tests need the linear render data, not tone-mapped previews.
"""
import json
import os
from pathlib import Path
import unittest

import numpy as np
from compare import frames


@unittest.skipUnless(os.environ.get('TILEINK_REFERENCE_RESULTS'), 'requires paired GPU captures')
class TransportSequences(unittest.TestCase):
    def setUp(self):
        self.root = Path(os.environ['TILEINK_REFERENCE_RESULTS'])

    def test_focus_through_water(self):
        # The central part of the tank sees the bed through two interfaces.
        # Primary-only photon lookup leaves the bed exactly unchanged, even
        # when the peripheral floor shows a measurable difference.
        meta = json.loads((self.root.parent/'lt9-water/scene.json').read_text())
        self.assertEqual(meta['scene'], 'water')
        h, w = meta['height'], meta['width']
        baseline = 'stratified' if (self.root/'stratified/water').is_dir() else 'fast'
        for api in ['dx12', 'vulkan']:
            with self.subTest(api=api):
                a, b = [frames(self.root/mode/'water', meta, f'{api}-16')
                        [:, h//3:h//2, w//4:3*w//4] for mode in (baseline, 'photons')]
                self.assertTrue(np.isfinite(b).all())
                self.assertGreater(np.any(a != b, axis=-1).mean(), .1)
                self.assertAlmostEqual(b.sum(dtype=np.float64)/a.sum(dtype=np.float64),
                                       1., delta=.05)

    def test_sorted_paths_preserve_radiance(self):
        for scene in ['interior', 'glass']:
            meta = json.loads((self.root.parent/f'lt9-{scene}/scene.json').read_text())
            for api in ['dx12', 'vulkan']:
                for spp in [1, 2, 4, 8, 16]:
                    with self.subTest(scene=scene, api=api, spp=spp):
                        a, b = [frames(self.root/mode/scene, meta, f'{api}-{spp}')
                                for mode in ('wave', 'sorted')]
                        self.assertTrue(np.isfinite(b).all())
                        np.testing.assert_allclose(a, b, atol=1e-6, rtol=1e-5)


if __name__ == '__main__':
    unittest.main()
