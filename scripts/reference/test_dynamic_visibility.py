"""Exercise real glass contacts across the entire moving Blender sequence.

Set TILEINK_DYNAMIC_LIBRARY to the native HDRI exports and
TILEINK_DYNAMIC_BINARIES to the directory containing dx12.exe and vulkan.exe.
"""
import csv
import hashlib
import os
from pathlib import Path
import tempfile
import unittest

from benchmark import run
from native_budget import frame_metrics


def check_cycle(folder, api, height):
    timeline = folder / f'{api}-1-frames.csv'
    frame_metrics(timeline, 120)
    with timeline.open(newline='') as stream:
        replay = [int(row['frame']) for row in csv.DictReader(stream)
                  if row['phase'] == 'capture']
    if replay != list(range(132)):
        raise ValueError('missing warmup or motion frames during validation')
    digests = set()
    for tick in (0, 30, 60, 90):
        path = folder / f'{api}-1-{tick}.rgb'
        if path.stat().st_size != height * (height * 16 // 9) * 12:
            raise ValueError(f'incomplete RGB32F capture at {tick}')
        with path.open('rb') as image:
            digests.add(hashlib.file_digest(image, 'sha256').digest())
    if len(digests) != 4:
        raise ValueError('motion replay repeated a pose')


class DynamicVisibility(unittest.TestCase):
    @unittest.skipUnless(os.getenv('TILEINK_DYNAMIC_LIBRARY') and
                         os.getenv('TILEINK_DYNAMIC_BINARIES'),
                         'requires the native Blender exports and both GPU backends')
    def test_intersecting_glass_and_folded_edges(self):
        library = Path(os.environ['TILEINK_DYNAMIC_LIBRARY']).resolve()
        binaries = Path(os.environ['TILEINK_DYNAMIC_BINARIES']).resolve()
        # The watch dial intersects the crystal. The car has a thin folded
        # return at the window rim. A still frame misses both failure modes.
        for name, height in [('watch', 1080), ('car', 1440)]:
            for api in ('dx12', 'vulkan'):
                with self.subTest(scene=name, api=api), tempfile.TemporaryDirectory() as out:
                    run(binaries / f'{api}.exe', library / f'{name}-{height}', 'live', out,
                        TRACE_MODE='hybrid', TRACE_DIRECT='deferred', TRACE_SCHEDULE='local',
                        TRACE_SPP='1', TRACE_FRAMES='120', TRACE_ROULETTE='0',
                        TRACE_MOTION='full', TRACE_MOVE_PREFIX='Asset ',
                        TRACE_LINEAR='1', TRACE_CHECK_CYCLE='1')
                    check_cycle(Path(out), api, height)


if __name__ == '__main__':
    unittest.main()
