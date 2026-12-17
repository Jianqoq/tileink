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

    def test_blue_convergence_across_domains(self):
        if not (self.root/'decorrelated/interior').is_dir():
            self.skipTest('requires blue noise sweep')
        meta=json.loads((self.root.parent/'lt9-interior/scene.json').read_text())
        ref=frames(self.root.parent/'lt9-interior',meta,'cycles')
        for api in ('dx12','vulkan'):
            error=[]
            for n in [1,16]:
                rgb=frames(self.root/'decorrelated/interior',meta,f'{api}-{n}')
                error.append(np.mean((rgb-ref)**2))
            self.assertLess(error[1],.25*error[0])

    def test_finite_emitter_estimate_and_guide_history(self):
        for scene, a, b in [('water','mis','vcm'), ('glass','mis','vcm'),
                            ('machine','mis','vcm'), ('interior','mis-world','field')]:
            if not (self.root/b/scene).exists():
                self.skipTest('needs finite-emitter and field sweeps')
            meta=json.loads((self.root.parent/f'lt9-{scene}/scene.json').read_text())
            for api in ('dx12','vulkan'):
                with self.subTest(api=api,scene=scene):
                    x,y=[frames(self.root/stage/scene, meta, f'{api}-16') for stage in [a,b]]
                    self.assertTrue(np.isfinite(y).all())
                    self.assertFalse(np.array_equal(x,y))
                    self.assertAlmostEqual(y.sum(dtype=float)/x.sum(dtype=float),1.,delta=.05)
                    if b=='field':
                        # Nothing can have been learned before the first frame.
                        np.testing.assert_allclose(x[0],y[0],rtol=1e-5,atol=1e-6)

    def test_sorted_paths_preserve_radiance(self):
        for scene in ['interior', 'glass']:
            meta = json.loads((self.root.parent/f'lt9-{scene}/scene.json').read_text())
            for api in ['dx12', 'vulkan']:
                for spp in [1, 2, 4, 8, 16]:
                    with self.subTest(scene=scene, api=api, spp=spp):
                        a, b = [frames(self.root/mode/scene, meta, f'{api}-{spp}')
                                for mode in (('stratified','fused') if (self.root/'fused').exists() else ('wave', 'sorted'))]
                        self.assertTrue(np.isfinite(b).all())
                        np.testing.assert_allclose(a, b, atol=1e-6, rtol=1e-5)


if __name__ == '__main__':
    unittest.main()
