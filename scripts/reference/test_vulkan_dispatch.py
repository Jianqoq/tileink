"""Regression test for sustained lighting spikes during fixed-camera rendering.

Set TILEINK_VULKAN_TRACE to the Vulkan reference_trace executable and
TILEINK_VULKAN_SCENE to a native scene directory to run the GPU workload.
"""
import csv
import os
from pathlib import Path
import statistics
import subprocess
import tempfile
import unittest

from native_budget import frame_metrics


def longest_burst(times):
    """Longest run above twice the median, including the first measured frame."""
    threshold = 2 * statistics.median(times)
    longest = run = 0
    for value in times:
        run = run + 1 if value > threshold else 0
        longest = max(longest, run)
    return longest


def check_timeline(path, count):
    summary = frame_metrics(path, count)
    with path.open(newline='') as f:
        times = [float(row['gpu_ms']) for row in csv.DictReader(f)
                 if row['phase'] == 'measure']
    return longest_burst(times), summary


class VulkanDispatch(unittest.TestCase):
    def test_counts_consecutive_slow_frames(self):
        steady = [7.] * 16
        self.assertEqual(longest_burst(steady + [41., 41., 41., 14.] + steady), 3)
        self.assertEqual(longest_burst([25.] + steady + [25.]), 1)
        self.assertEqual(longest_burst([41., 41., 41.] + steady), 3)
        self.assertEqual(longest_burst(steady), 0)

    @unittest.skipUnless(os.getenv('TILEINK_VULKAN_TRACE') and os.getenv('TILEINK_VULKAN_SCENE'),
                         'requires the Vulkan trace executable and a real scene')
    def test_fixed_camera_gpu(self):
        count = 4000
        base = {k: v for k, v in os.environ.items() if not k.startswith('TRACE_')}
        for schedule, mode in [('mega', 'hybrid'), ('local', 'hybrid'), ('local', 'path')]:
            with self.subTest(schedule=schedule, mode=mode), tempfile.TemporaryDirectory() as out:
                env = dict(base, TRACE_SCHEDULE=schedule, TRACE_MODE=mode,
                           TRACE_ROULETTE='0', TRACE_SPP='1', TRACE_FRAMES=str(count),
                           TRACE_TIMINGS_ONLY='1')
                if mode == 'hybrid':
                    env['TRACE_DIRECT'] = 'deferred'
                subprocess.run([env['TILEINK_VULKAN_TRACE'], env['TILEINK_VULKAN_SCENE'],
                                'live', out], check=True, env=env)
                longest, summary = check_timeline(Path(out) / 'vulkan-1-frames.csv', count)
                self.assertLess(longest, 3, summary)


if __name__ == '__main__':
    unittest.main()
