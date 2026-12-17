import csv
import json
import unittest
from tempfile import TemporaryDirectory
from pathlib import Path
import numpy as np
from compare import metric, frames, report
from report import write_report
from benchmark import SCENES, options, export_settings
from performance import comparison
from sweep import convergence, sweep


class ReferenceMetrics(unittest.TestCase):
    def test_paired_experiments_change_only_the_requested_controls(self):
        base = options('stratified')
        self.assertEqual(options('wave'), base | {'TRACE_SCHEDULE': 'wave'})
        self.assertEqual(options('conditional'), base | {'TRACE_LIGHTING': 'conditional'})
        self.assertEqual(options('guided'), base | {'TRACE_GUIDING': 'on'})
        self.assertEqual(options('fanout'), options('caustics') | {'TRACE_FX': 'caustics4'})
        for name in ('nrc', 'sharc'):
            self.assertEqual(options('interval-'+name), options(name) | {'TRACE_FX': name+'4'})
        for name in ('rr', 'relax', 'reblur'):
            self.assertEqual(options('primary-'+name), options(name) | {'TRACE_OPTICS': 'off'})
            self.assertEqual(options('optical-'+name), options(name) | {'TRACE_OPTICS': 'on'})
        self.assertEqual(export_settings('detail-glass'), ('glass', ['--detail']))
        self.assertEqual(export_settings('frosted'), ('glass', ['--glass-roughness', '0.58']))
        with self.assertRaises(ValueError):
            export_settings('detail-optics')

    def test_time_convergence_compares_real_costs(self):
        self.assertAlmostEqual(convergence(0.20, 0.10, 2.0, 8.0), 0.5)
        self.assertAlmostEqual(convergence(0.10, 0.20, 2.0, 4.0), -1.0)
        for value in (0, None, 1.0, 2.0):
            self.assertIsNone(convergence(0.20, 0.10, 2.0, value))
        self.assertIsNone(convergence(0.20, 0, 1.0, 4.0))

    def test_sweep_pairs_backends_and_measures_convergence(self):
        with TemporaryDirectory() as temp:
            root = Path(temp)
            dest = root/'raw'/'interior'
            dest.mkdir(parents=True)
            (root/'scene.json').write_text(json.dumps(dict(width=2,height=1,cameras=[{},{}])))
            for i in range(2):
                np.ones((1,2,3), '<f4').tofile(root/f'cycles-{i}.rgb')
                for api in ('dx12','vulkan'):
                    for spp in (1,4):
                        np.full((1,2,3), 1+spp**-0.5, '<f4').tofile(dest/f'{api}-{spp}-{i}.rgb')
                    (dest/f'{api}.csv').write_text(
                        'spp,peak_bytes,initial_bytes\n1,2097152,1048576\n4,2097152,1048576\n')
            rows = list(sweep(root, dest))
            self.assertEqual(len(rows), 4)
            self.assertEqual(rows[-1]['convergence'], 0.5)
            self.assertEqual(rows[-1]['motion'], 0)
            self.assertEqual(rows[0]['delta_mib'], 1)
            with (root/'results.csv').open('w',newline='') as f:
                writer = csv.DictWriter(f, rows[0].keys())
                writer.writeheader()
                writer.writerows(rows)
            comparison(root)
            self.assertNotIn('/*DATA*/', (root/'comparison.html').read_text(encoding='utf8'))
            (dest/'vulkan.csv').write_text('spp,peak_bytes,initial_bytes\n1,1,0\n')
            with self.assertRaisesRegex(ValueError, 'different SPP'):
                list(sweep(root, dest))

    def test_workloads_do_not_inherit_reuse(self):
        self.assertEqual(options('gi')['TRACE_REUSE'], 'gi')
        self.assertEqual(options('rr')['TRACE_REUSE'], 'off')
        self.assertEqual(options('adaptive2')['TRACE_SAMPLING'], 'adaptive')
        with self.assertRaises(ValueError):
            options('unknown')

    def test_energy_and_camera_motion(self):
        a = np.array([[[[2.,1.,0.]]],[[[0.,2.,1.]]]])
        self.assertEqual(metric(a,a)['motion_residual'],0)
        self.assertEqual(metric(a,2*a)['energy_ratio'],2)
        self.assertEqual(metric(a,a+1)['bias'],1)
        self.assertEqual(metric(a,a+1)['error_variance'],0)
        self.assertEqual(metric(a,a[::-1])['motion_residual'],8/3)
        self.assertIsNone(metric(a[:1],a[:1])['motion_residual'])
        self.assertIsNone(metric(a*0,a)['energy_ratio'])

    def test_invalid_frames_fail_closed(self):
        a = np.ones((1,3,4,3))
        for b in (a[:,:,:2],a*np.nan,a*np.inf):
            with self.assertRaises(ValueError):
                metric(a,b)
        with TemporaryDirectory() as temp:
            folder=Path(temp)
            a.astype('<f4').tofile(folder/'bad-0.rgb')
            with self.assertRaises(ValueError):
                frames(folder,dict(width=4,height=2,cameras=[{}]),'bad')

            with (folder/'bad-0.rgb').open('ab') as output:
                output.write(b'x')
            with self.assertRaises(ValueError):
                frames(folder,dict(width=4,height=3,cameras=[{}]),'bad')

    def test_comparison_and_offline_review_share_the_same_samples(self):
        with TemporaryDirectory() as temp:
            folder = Path(temp)
            scene = dict(width=2, height=2, cameras=[{}, {}], samples=512, bounces=6)
            (folder/'scene.json').write_text(json.dumps(scene))
            for prefix, value in [('cycles', 1), ('dx12-8', 2), ('vulkan-8', 1.5)]:
                for i in range(2):
                    np.full((2,2,3), value, dtype='<f4').tofile(folder/f'{prefix}-{i}.rgb')
            entries = report(folder, [8])
            self.assertEqual(entries[8]['backends']['mae'], 0.5)
            self.assertEqual(entries[8]['dx12']['energy_ratio'], 2)
            self.assertEqual(entries[8]['vulkan']['bias'], 0.5)
            write_report(folder, entries)
            html = (folder/'review.html').read_text(encoding='utf8')
            for name in ('dx12-8-0.png','vulkan-8-0.png','cycles-0.png'):
                self.assertIn(name, html)
            self.assertIn('optics', SCENES)
            for name in SCENES:
                scene['scene'] = name
                (folder/'scene.json').write_text(json.dumps(scene))
                write_report(folder, entries)
                html = (folder/'review.html').read_text(encoding='utf8')
                self.assertIn(f'href="{name}.blend"', html)
                self.assertIn(f'href="{name}.glb"', html)


if __name__=='__main__':
    unittest.main()
