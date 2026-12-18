"""Measure the cost of meeting fixed scene-linear Cycles error limits.

Use release reference_trace binaries built with the same TRACE_SWEEP harness.
The two binary directories must each contain dx12.exe and vulkan.exe.
Only a single benchmark should use the GPU during the timed pass.
"""
import argparse
import csv
import json
from pathlib import Path
from statistics import mean, median
import tempfile

import numpy as np

from benchmark import run
from compare import metric

SCENES = ('lounge', 'atrium', 'car', 'watch')
HEIGHTS = (1080, 1440, 2160)
METRICS = ('rmse', 'mae', 'bias', 'p99', 'energy_ratio')


def read(path):
    with path.open(newline='') as f:
        return list(csv.DictReader(f))


def write(path, rows):
    with path.open('w', newline='') as f:
        writer = csv.DictWriter(f, fieldnames=rows[0], lineterminator='\n')
        writer.writeheader()
        writer.writerows(rows)


def passed(row, target):
    return all(0 <= float(row[k]) <= float(target[k]) for k in ('rmse', 'mae'))


def limits(rows):
    targets = {}
    for r in rows:
        key = (r['scene'], int(r['height']), int(r['spp']))
        if key in targets or not all(0 < float(r[k]) < float('inf') for k in ('rmse', 'mae')):
            raise ValueError(f'invalid target {key}')
        targets[key] = r
    return targets


def candidates(rows, target):
    # Do not assume error decreases with SPP. A single high-error path
    # can move an otherwise well converged estimate away from the reference.
    return sorted({int(r['spp']) for r in rows if passed(r, target)})


def read_rgb(path, height, width):
    if path.stat().st_size != height * width * 12:
        raise ValueError(f'incomplete RGB32F image: {path}')
    return np.memmap(path, '<f4', 'r', shape=(1, height, width, 3))


def measure(exe, source, budgets, count):
    meta = json.loads((source / 'scene.json').read_text())
    h, w = meta['height'], meta['width']
    if (meta['samples'], meta['bounces'], len(meta['cameras'])) != (512, 6, 1):
        raise ValueError('expected one 512 SPP, six-bounce reference per export')
    api = exe.stem
    with tempfile.TemporaryDirectory() as scratch:
        run(exe, source, 'live', scratch, TRACE_SWEEP=','.join(map(str, budgets)),
            TRACE_FRAMES=str(count), TRACE_MODE='path', TRACE_SCHEDULE='local', TRACE_ROULETTE='0')
        for n in budgets:
            dest = Path(scratch) / str(n)
            events = read(dest / f'{api}-{n}-frames.csv')
            if (len(events) != count + 1 or events[0]['phase'] != 'prefix'
                    or any(int(r['frame']) != i or (i and r['phase'] != 'measure')
                           for i, r in enumerate(events))):
                raise ValueError('missing warmup or timed frames')
            wall, gpu = ([float(r[k]) for r in events[1:]] for k in ('wall_ms', 'gpu_ms'))
            if not all(0 < t < float('inf') for t in wall + gpu):
                raise ValueError('invalid timing')
            [stats] = read(dest / f'{api}.csv')
            if int(stats['spp']) != n or int(stats['frames']) != count or int(stats['peak_bytes']) <= 0:
                raise ValueError('invalid measurement metadata')
            quality = metric(read_rgb(source / 'cycles-0.rgb', h, w),
                             read_rgb(dest / f'{api}-{n}-{count-1}.rgb', h, w))
            yield dict(spp=n, frames=count, wall_ms=mean(wall), gpu_ms=mean(gpu),
                       wall_p50_ms=median(wall), peak_mib=int(stats['peak_bytes']) / 2**20,
                       **{k: quality[k] for k in METRICS},
                       **{f'wall_{i+1}_ms': v for i, v in enumerate(wall)},
                       **{f'gpu_{i+1}_ms': v for i, v in enumerate(gpu)})


def compare(args):
    targets = limits(read(args.targets))
    curve = read(args.curve)
    timed = []
    order = ('before', 'after')
    for h in HEIGHTS:
        for i, scene in enumerate(SCENES):
            source = args.library / f'{scene}-{h}'
            meta = json.loads((source / 'scene.json').read_text())
            if meta['height'] != h or meta['width'] != h * 16 // 9:
                raise ValueError(f'wrong resolution in {source}')
            for j, api in enumerate(('dx12', 'vulkan')):
                for build in (order if (i+j) % 2 == 0 else order[::-1]):
                    rows = [r for r in curve if r['scene'] == scene and int(r['height']) == h
                            and r['api'] == api and r['build'] == build]
                    exe = getattr(args, build) / f'{api}.exe'
                    if args.refresh:
                        counts = sorted({int(row['spp']) for row in rows})
                        if not counts:
                            raise ValueError(f'no curve for {scene}, {h}, {api}, {build}')
                        rows = list(measure(exe, source, counts, 1))
                    waiting = {n: candidates(rows, targets[scene, h, n]) for n in (16, 64)}
                    while waiting:
                        if not all(waiting.values()):
                            raise ValueError(f'no qualifying budget for {scene}, {h}, {api}, {build}, {waiting}')
                        budgets = sorted({ns[0] for ns in waiting.values()})
                        for r in measure(exe, source, budgets, args.frames):
                            for level, ns in list(waiting.items()):
                                if ns[0] != r['spp']:
                                    continue
                                ok = passed(r, targets[scene, h, level])
                                timed.append(dict(scene=scene, height=h, api=api, build=build,
                                                  cycles_spp=level, passed=int(ok), **r))
                                print(scene, h, api, build, level, r['spp'], round(r['wall_ms'], 2), ok, flush=True)
                                write(args.output, timed)
                                if ok:
                                    del waiting[level]
                                else:
                                    ns.pop(0)


def detail_limits(target, baseline):
    keys = ('rmse', 'mae', 'p99')
    if not all(0 < float(r[k]) < float('inf') for k in keys for r in (baseline, target)):
        raise ValueError('invalid detail threshold')
    return {k: min(float(baseline[k]), float(target[k])) for k in keys}


def check_detail(args):
    """Also protect the old attained quality and the high-error tail at Cycles 64."""
    targets = limits(read(args.targets))
    curve, matched = read(args.curve), read(args.detail_from)
    reference = read(args.detail_reference) if args.detail_reference else matched
    results = []
    for h in HEIGHTS:
        for scene in SCENES:
            for api in ('dx12', 'vulkan'):
                def matches(row):
                    return row['scene'] == scene and int(row['height']) == h and row['api'] == api

                def confirmed(data, build):
                    found = [r for r in data if matches(r) and int(r['cycles_spp']) == 64
                             and int(r['passed']) and r['build'] == build]
                    if len(found) != 1 or int(found[0]['frames']) != args.frames:
                        raise ValueError(f'incompatible measurements for {scene}, {h}, {api}, {build}')
                    return found[0]

                gate = detail_limits(targets[scene, h, 64], confirmed(reference, 'before'))

                def meets(r):
                    return all(0 <= float(r[k]) <= limit for k, limit in gate.items())

                # A frozen gate lets two later revisions repeat a historical
                # comparison without moving the target with either revision.
                for build in (('before', 'after') if args.detail_reference else ('after',)):
                    row = confirmed(matched, build)
                    options = sorted({int(r['spp']) for r in curve if matches(r) and r['build'] == build
                                      and int(r['spp']) > int(row['spp']) and meets(r)})
                    while True:
                        ok = meets(row)
                        results.append(dict(row, passed=int(ok)))
                        write(args.output, results)
                        print(scene, h, api, build, row['spp'], ok, flush=True)
                        if ok:
                            break
                        if not options:
                            raise ValueError(f'no confirmed detail match for {scene}, {h}, {api}, {build}')
                        [r] = measure(getattr(args, build) / f'{api}.exe', args.library / f'{scene}-{h}',
                                      [options.pop(0)], args.frames)
                        row = dict(scene=scene, height=h, api=api, build=build, cycles_spp=64, **r)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    for name in ('library', 'before', 'after', 'targets', 'curve', 'output'):
        p.add_argument(name, type=Path)
    p.add_argument('--frames', type=int, default=3)
    options = p.add_mutually_exclusive_group()
    options.add_argument('--detail-from', type=Path, help='protect RMSE, MAE and P99 using a previous match CSV')
    options.add_argument('--refresh', action='store_true', help='rerender each point of the input curve before timing')
    p.add_argument('--detail-reference', type=Path,
                   help='apply a historical match CSV before limits to both builds in --detail-from')
    args = p.parse_args()
    if args.detail_reference and not args.detail_from:
        p.error('--detail-reference requires --detail-from')
    if args.frames < 1 or args.output.exists():
        p.error('need positive frame count and a new output path')
    for name in ('library', 'before', 'after'):
        setattr(args, name, getattr(args, name).resolve())
    if args.detail_from:
        check_detail(args)
    else:
        compare(args)


if __name__ == '__main__':
    main()
