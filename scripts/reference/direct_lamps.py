"""Isolate primary point-light shading on the exported Blender lounge.

With no world, emission or indirect bounces, the sum of independent single
lights gives a linear reference for the same BRDF and ray-query visibility.
The original Cycles image uses different lights and is not compared here.
"""
import argparse
import csv
import json
from pathlib import Path
import shutil
from tempfile import TemporaryDirectory

import numpy as np

from benchmark import run
from compare import frames, metric

# Blender world space (Z up), radiant intensity per channel.
POINTS = [
    [[-.37, -.16, .43], [.245, .152, .082]],
    [[.36, -.07, .35], [.079, .14, .24]],
    [[.04, .346, .318], [.044, .037, .022]],
]


def compare(scene, binaries, output, count, deferred_first=False):
    modes = ['integrated', 'deferred']
    if deferred_first:
        modes.reverse()
    meta = json.loads((scene/'scene.json').read_text())
    meta.update(environment=None, sky=[0, 0, 0], bounces=0)
    for mesh in meta['meshes']:
        mesh['emission'] = [0, 0, 0]
    output.mkdir(parents=True, exist_ok=False)
    with TemporaryDirectory(dir=output) as tmp, (output/'results.csv').open('x', newline='') as out:
        src = Path(tmp)
        for f in [scene/'triangles.bin', *scene.glob('base-*.rgba')]:
            shutil.copyfile(f, src/f.name)
        (src/'scene.json').write_text(json.dumps(meta))
        (output/'scene.json').write_text(json.dumps(meta, indent=2))
        writer = None
        for api in ('dx12', 'vulkan'):
            def render(points, mode, count):
                run(binaries/f'{api}.exe', src, 'live', src,
                    TRACE_MODE='hybrid', TRACE_DIRECT=mode, TRACE_POINTS=json.dumps(points),
                    TRACE_LINEAR='1', TRACE_FRAMES=str(count), TRACE_SPP='1')
                return frames(src, meta, f'{api}-1')

            reference = sum(render([p], 'integrated', 1).astype('d') for p in POINTS)
            reference.astype('<f4').tofile(output/f'{api}-reference.rgb')
            for order, mode in enumerate(modes + modes[::-1]):
                image = render(POINTS, mode, count)
                err = metric(reference, image)
                image.astype('<f4').tofile(output/f'{api}-{mode}.rgb')
                with (src/f'{api}.csv').open(newline='') as f:
                    [timing] = csv.DictReader(f)
                with (src/f'{api}-1-passes.csv').open(newline='') as f:
                    passes = {r['pass']: float(r['mean_ms']) for r in csv.DictReader(f)}
                if (int(timing['frames']) != count or int(timing['spp']) != 1
                        or ('Deferred direct' in passes or 'Hybrid lighting' in passes)
                        != (mode == 'deferred')):
                    raise ValueError(f'unexpected lighting path {passes}')
                if mode == 'deferred' and err['rmse'] > 1e-5 * max(1, float(reference.mean())):
                    raise ValueError(f'point light sum mismatch {api}: {err}')
                row = dict(api=api, order=order, mode=mode, **timing,
                           direct_ms=passes.get('Deferred direct', 0),
                           transport_ms=passes.get('Hybrid lighting', passes.get('Ray transport')),
                           rmse=err['rmse'],
                           energy=err['energy_ratio'], peak_error=err['peak'])
                if writer is None:
                    writer = csv.DictWriter(out, tuple(row), lineterminator='\n')
                    writer.writeheader()
                writer.writerow(row)
                out.flush()
                print(api, mode, row['median'], row['rmse'], flush=True)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('library', type=Path)
    parser.add_argument('binaries', type=Path)
    parser.add_argument('output', type=Path)
    parser.add_argument('--frames', type=int, default=48)
    parser.add_argument('--deferred-first', action='store_true')
    args = parser.parse_args()
    if args.frames <= 0:
        parser.error('expected a positive frame count')
    compare(args.library.resolve()/'lounge-1080', args.binaries.resolve(), args.output.resolve(),
            args.frames, args.deferred_first)
