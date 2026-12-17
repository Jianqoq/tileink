import json
import unittest
from tempfile import TemporaryDirectory
from pathlib import Path
import numpy as np
from compare import metric, frames, report
from report import write_report


class ReferenceMetrics(unittest.TestCase):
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
            for name in ('workshop', 'automotive', 'machine', 'interior', 'glass'):
                scene['scene'] = name
                (folder/'scene.json').write_text(json.dumps(scene))
                write_report(folder, entries)
                html = (folder/'review.html').read_text(encoding='utf8')
                self.assertIn(f'href="{name}.blend"', html)
                self.assertIn(f'href="{name}.glb"', html)


if __name__=='__main__':
    unittest.main()
