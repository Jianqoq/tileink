"""Opt-in GPU replay checks. Point TILEINK_ADAPTIVE_RESULTS at a paired sweep."""
import json
import os
from pathlib import Path
import unittest

import numpy as np
from compare import frames


@unittest.skipUnless(os.getenv('TILEINK_ADAPTIVE_RESULTS'), 'requires paired adaptive captures')
class AdaptiveSequences(unittest.TestCase):
    def setUp(self):
        self.root = Path(os.environ['TILEINK_ADAPTIVE_RESULTS'])

    def rgb(self, stage, scene, api, spp):
        folder = self.root/stage/scene
        return frames(folder, json.loads((folder/'scene.json').read_text()), f'{api}-{spp}')

    def test_sparse_preserves_all_paths_and_early_stop_needs_history(self):
        for scene in ('interior', 'glass'):
            for api in ('dx12', 'vulkan'):
                for spp in (1, 2, 4, 8, 16):
                    with self.subTest(scene=scene, api=api, spp=spp):
                        cost, sparse, stop = [self.rgb(s, scene, api, spp)
                                              for s in ('cost', 'sparse', 'stop')]
                        np.testing.assert_array_equal(cost, sparse)
                        np.testing.assert_array_equal(stop[:3], sparse[:3])
                        self.assertTrue(np.isfinite(stop).all())
                        if spp == 16:
                            self.assertTrue(np.any(stop[3:] != sparse[3:]))

    def test_incremental_guide_starts_on_the_same_level_after_a_cut(self):
        # The drivers warm up for different numbers of frames. An inherited
        # phase changes a whole bank of directions on the first trained frame.
        for scene in ('interior', 'machine'):
            for spp in (1, 4, 16):
                with self.subTest(scene=scene, spp=spp):
                    dx, vk = [self.rgb('incremental', scene, api, spp)
                              for api in ('dx12', 'vulkan')]
                    self.assertLess(np.mean(np.abs(dx[1]-vk[1])), 0.001)
