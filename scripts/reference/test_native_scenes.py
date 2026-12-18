import json
import math
import os
import unittest
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest.mock import patch

import numpy as np

from compare import frames
from native_review import allocation_stats, entries, error_profile, paired_rows
from native_scenes import export_args, SCENES, SIZES
from native_sweep import reference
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

    def test_native_exports(self):
        args = export_args('atrium', 2160, Path('models'), Path('worlds'), 512)
        self.assertEqual(args[2:6], ['--width','3840','--height','2160'])
        self.assertIn('--world-only', args)
        self.assertNotIn('--assets', args)
        car = export_args('car', 1080, Path('models'), Path('worlds'), 1024, 90)
        self.assertIn('--assets', car)
        self.assertEqual(car[-4:], ['--turn','90','--frames','3'])


class NativeReference(unittest.TestCase):
    def test_actual_path_counts_exclude_unfunded_samples(self):
        with TemporaryDirectory() as td:
            root = Path(td)
            folder = root/'current/adaptive2/test'
            folder.mkdir(parents=True)
            r = dict(stage='adaptive2', spp='4', width='4', height='1', cameras='1',
                     scene='test', run='current', api='dx12', target_error='0.01')
            path = folder/'dx12-4-0.paths'
            path.write_text('14,2,1')
            self.assertEqual(allocation_stats(root, r), (3.5,.5,.25))
            for invalid in ('17,2,1', '14,0,1', '9,2,1'):
                path.write_text(invalid)
                with self.assertRaises(ValueError):
                    allocation_stats(root, r)
            r['target_error']='0'
            self.assertEqual(allocation_stats(root, r), (4,0,0))

    def test_pairing_requires_identical_capture_conditions(self):
        r = dict(stage='stratified', spp='4', scene='test', library='lib', api='dx12',
                 frames='36', settle='5', cameras='1', cycles_spp='512', median='2', rmse='0.5')
        with patch('native_review.entries', side_effect=[[r.copy()], [r.copy()]]):
            after, before = paired_rows(Path(), [], [])
            self.assertEqual(after['mse_ms'], .5)
            self.assertEqual(before['phase'], 'before')
        low = dict(r, spp='2', median='1', rmse='0.7')
        with patch('native_review.entries', side_effect=[
                [low, r.copy()], [dict(low, rmse='0.6'), dict(r, rmse='0.55')]]):
            after_low, _, after_high, before_high = paired_rows(Path(), [], [])
            self.assertEqual(after_low['matched_spp'], 2)
            self.assertIsNone(after_high['matched_ms'])
            self.assertEqual(before_high['matched_ms'], 2)
        for k in ('frames','settle','cameras','cycles_spp','api'):
            with patch('native_review.entries', side_effect=[[r], [dict(r, **{k:'0'})]]):
                with self.assertRaises(ValueError):
                    list(paired_rows(Path(), [], []))

    def test_review_recomputes_rmse_before_counting_extreme_pixels(self):
        with TemporaryDirectory() as td:
            root = Path(td)
            native = root/'run/stratified/test'
            native.mkdir(parents=True)
            (root/'library/test').mkdir(parents=True)
            row = dict(run='run', scene='test', library='library', stage='stratified',
                       api='dx12', spp='1', cameras='1', rmse=math.sqrt(5/2))
            np.zeros(6, '<f4').tofile(root/'library/test/cycles-0.rgb')
            np.array([[1]*3,[2]*3], '<f4').tofile(native/'dx12-1-0.rgb')
            result = error_profile(root, row)
            self.assertAlmostEqual(result['tail_fraction'], .8)
            self.assertEqual(result['highlight_pixels'], 2)
            # A bright outlier on dark geometry must not change the mask.
            np.array([[1]*3,[0]*3], '<f4').tofile(root/'library/test/cycles-0.rgb')
            row['rmse'] = math.sqrt(2)
            result = error_profile(root, row)
            self.assertEqual(result['highlight_pixels'], 1)
            self.assertEqual(result['highlight_rmse'], 0)
            self.assertAlmostEqual(result['log_rmse'], math.log2(3)/math.sqrt(2))
            row['rmse'] = '0'
            with self.assertRaises(ValueError):
                error_profile(root, row)

    @patch('native_sweep.SIZES', {1: 2})
    def test_signature_tracks_only_shaded_attributes(self):
        with TemporaryDirectory() as td:
            root = Path(td)
            mesh = np.ones((3, 8), '<f4')
            material = dict(count=3)
            def export():
                meta = dict(width=2, height=1, cameras=[{}], samples=32, meshes=[material],
                            environment=dict(source="studio.exr", size=[1, 1]))
                (root/'scene.json').write_text(json.dumps(meta))
                mesh.tofile(root/'triangles.bin')
                return reference(root, 1)
            (root/'environment.f32').write_bytes(bytes(12))
            (root/'cycles-0.rgb').write_bytes(bytes(24))
            before = export()
            mesh[0,7] = .99
            self.assertEqual(before, export())
            mesh[0,2] = .99
            self.assertNotEqual(before, export())
            material['texture'] = 0
            (root/'base-0.rgba').write_bytes(bytes(4))
            mapped = export()
            mesh[0,7] = .98
            self.assertNotEqual(mapped, export())
            (root/'environment.f32').write_bytes(bytes(11))
            with self.assertRaises(ValueError):
                export()
            (root/'environment.f32').write_bytes(bytes(12))
            (root/'cycles-0.rgb').write_bytes(bytes(23))
            with self.assertRaises(ValueError):
                export()


@unittest.skipUnless(os.getenv('TILEINK_NATIVE_RESULTS'), 'requires native-resolution sweeps')
class NativeCaptures(unittest.TestCase):
    def setUp(self):
        self.root = Path(os.environ['TILEINK_NATIVE_RESULTS'])

    def test_native_matrix_and_convergence(self):
        rows = list(entries(self.root, [('library', 'native'), ('library', 'history')]))
        actual = {(r['scene'], r['api'], r['stage'], int(r['spp'])): r for r in rows}
        for scene in SCENES:
            previous = None
            for h in SIZES:
                key = f'{scene}-{h}'
                sig = reference(self.root/'library'/key, h)
                if previous is not None:
                    self.assertEqual(sig, previous)
                previous = sig
                self.assertGreaterEqual(sig['samples'], 512)
                for api in ('dx12','vulkan'):
                    for stage in (['stratified','adaptive2','guided'] if scene=='lounge'
                                  else ['stratified']):
                        with self.subTest(scene=key, api=api, stage=stage):
                            series = [actual[key, api, stage, n] for n in (1, 2, 4)]
                            for r in series:
                                self.assertGreater(int(r['peak_bytes']), int(r['initial_bytes']))
                                self.assertGreater(float(r['median']), 0)
                                self.assertGreaterEqual(float(r['p95']), float(r['median']))
                            self.assertLess(float(series[-1]['rmse']), float(series[0]['rmse']))

    def test_rotated_hdri_matches_corresponding_cycles_frame(self):
        folder = self.root/'rotation/car-1080'
        meta = json.loads((folder/'scene.json').read_text())
        self.assertGreaterEqual(meta['samples'], 1024)
        self.assertEqual(len(meta['cameras']), 3)
        self.assertEqual(len({tuple(c['eye']) for c in meta['cameras']}), 1)
        self.assertEqual(len({tuple(c['target']) for c in meta['cameras']}), 1)
        ref = frames(folder, meta, 'cycles')
        for api in ('dx12','vulkan'):
            data = frames(self.root/'spin/stratified/car-1080', meta, f'{api}-8')
            for i, frame in enumerate(data):
                with self.subTest(api=api, frame=i):
                    errors = np.abs(ref-frame).mean(axis=(1,2,3), dtype=float)
                    self.assertTrue(np.isfinite(errors).all())
                    self.assertLess(errors[i], min(np.delete(errors, i)))
                    self.assertAlmostEqual(frame.mean(dtype=float)/ref[i].mean(dtype=float),
                                           1, delta=.02)


@unittest.skipUnless(os.getenv('TILEINK_PAIRED_RESULTS'), 'requires before/after sweeps')
class AdaptiveCaptures(unittest.TestCase):
    def test_target_preserves_low_budgets_and_bounds_early_stopping(self):
        from hashlib import sha256
        root = Path(os.environ['TILEINK_PAIRED_RESULTS'])
        rows = paired_rows(root, [('library','adaptive-after'), ('library','full-after')],
                           [('library','adaptive-before'), ('library','native')])
        current = {(r['stage'], r['scene'], r['api'], int(r['spp'])): r
                   for r in rows if r['phase']=='after'}

        def capture(r):
            stem = f"{r['api']}-{r['spp']}-0.rgb"
            return sha256((root/r['run']/r['stage']/r['scene']/stem).read_bytes()).digest()

        saved = 0
        for name in SCENES:
            for height in SIZES:
                for api in ('dx12', 'vulkan'):
                    for n in (1, 2, 4):
                        key = (f'{name}-{height}', api, n)
                        adaptive = current[('adaptive2', *key)]
                        full = current[('stratified', *key)]
                        with self.subTest(key=key):
                            self.assertLessEqual(adaptive['actual_spp'], n)
                            if n <= 2:
                                self.assertEqual(capture(adaptive), capture(full))
                            else:
                                saved += n-adaptive['actual_spp']
                                self.assertGreaterEqual(adaptive['actual_spp'], n/2)
        self.assertGreater(saved, 0)
