"""Interleave A/B/B/A on slow pairs. Retain the original sweep, including regressions."""
import argparse
import csv
import filecmp
import json
from pathlib import Path
from tempfile import TemporaryDirectory

from benchmark import run
from viewport_review import load
from viewport_sweep import pan_input


def regressions(root, prior=None):
    selected = set()
    if prior:
        with prior.open(newline='') as stream:
            selected = {(row['stage'], row['scene'], row['api'], row['spp'])
                        for row in csv.DictReader(stream)}
    for case in ('hybrid', 'path', 'pan'):
        before = load(root, case, 'before')
        for key, row in load(root, case, 'final').items():
            old = before[key]
            if ((case, *key) in selected or float(row['median']) > float(old['median']) or
                    float(row['p95']) > 1.05*float(old['p95'])):
                yield case, key, row['mode']


def repeat(root, binaries, frames, api_filter=None, prior=None):
    filename = 'viewport-repeat' + (f'-{api_filter}' if api_filter else '') + '.csv'
    with (root/filename).open('x', newline='') as out:
        writer = None
        for case, (scene, api, n), mode in regressions(root, prior):
            if api_filter and api != api_filter:
                continue
            with TemporaryDirectory(dir=root) as tmp:
                source = root/'library'/scene
                if case == 'pan':
                    meta = json.loads((source/'scene.json').read_text())
                    source = pan_input(source, meta, Path(tmp))
                for i, phase in enumerate(['before', 'final', 'final', 'before']):
                    dst = Path(tmp)/str(i)
                    run(binaries/phase/f'{api}.exe', source, 'live', dst,
                        TRACE_MODE=mode, TRACE_LINEAR='1', TRACE_SPP=n, TRACE_FRAMES=str(frames))
                    with (dst/f'{api}.csv').open(newline='') as stream:
                        [timing] = csv.DictReader(stream)
                    with (dst/f'{api}-{n}-passes.csv').open(newline='') as stream:
                        passes = {p['pass']: float(p['mean_ms']) for p in csv.DictReader(stream)}
                    saved = root/f"{case}-{'before' if phase == 'before' else 'after'}"/scene
                    for index in range(2 if case == 'pan' else 1):
                        name = f'{api}-{n}-{index}.rgb'
                        if not filecmp.cmp(dst/name, saved/name, shallow=False):
                            raise ValueError(f'changed capture for {saved/name}')
                    row = dict(stage=case, scene=scene, api=api, order=i, phase=phase, **timing,
                               transport_ms=passes['Ray transport'],
                               primary_ms=sum(passes.get(k, 0) for k in
                                              ('Raster visibility', 'G-buffer resolve', 'Primary visibility')))
                    if writer is None:
                        writer = csv.DictWriter(out, tuple(row), lineterminator='\n')
                        writer.writeheader()
                    writer.writerow(row)
                    out.flush()
                    print(case, scene, api, n, phase, timing['median'], flush=True)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('root', type=Path)
    parser.add_argument('binaries', type=Path)
    parser.add_argument('--api', choices=['dx12', 'vulkan'])
    parser.add_argument('--include', type=Path, help='also repeat cases from a previous repeat CSV')
    parser.add_argument('--frames', type=int, default=48)
    args = parser.parse_args()
    if args.frames < 4 or args.frames % 4:
        parser.error('expected a positive multiple of four measured frames')
    repeat(args.root.resolve(), args.binaries.resolve(), args.frames, args.api, args.include)
