"""Pair native benchmark CSVs with independent scene-linear Cycles sequences."""
import argparse
import csv
import json
import math
from pathlib import Path
from compare import frames, metric


def convergence(initial_error, error, initial_cost, cost):
    """Power-law slope from the 1 SPP point. Non-increasing costs have no slope."""
    if not (initial_error and error and initial_cost and cost and cost > initial_cost):
        return None
    return math.log(initial_error / error) / math.log(cost / initial_cost)


def sweep(folder, results):
    meta = json.loads((folder / 'scene.json').read_text())
    ref = frames(folder, meta, 'cycles')
    counts = None
    for api in ['dx12', 'vulkan']:
        with (results / f'{api}.csv').open(newline='') as f:
            rows = list(csv.DictReader(f))
        samples = [int(row['spp']) for row in rows]
        if not samples or samples[0] != 1 or sorted(set(samples)) != samples:
            raise ValueError(f'{results}/{api} requires increasing SPP starting at one')
        if counts is not None and counts != samples:
            raise ValueError(f'{results} has different SPP across backends')
        counts = samples
        baseline = None
        for row in rows:
            spp = int(row['spp'])
            data = frames(results, meta, f'{api}-{spp}')
            all_frames = metric(ref, data)
            static = all_frames if len(ref) == 1 else metric(ref[:1], data[:1])
            elapsed = float(row['median']) if row.get('median') else None
            if baseline is None:
                baseline = all_frames['rmse']
                initial_ms = elapsed
            yield dict(stage=results.parent.name, scene=results.name, api=api, **row,
                       delta_mib=(int(row['peak_bytes'])-int(row['initial_bytes']))/2**20,
                       static_mae=static['mae'], static_rmse=static['rmse'],
                       motion=all_frames['motion_residual'], bias=all_frames['bias'],
                       energy=all_frames['energy_ratio'], rmse=all_frames['rmse'],
                       p99_error=all_frames['p99'],
                       convergence=convergence(baseline, all_frames['rmse'], 1, spp),
                       time_convergence=convergence(baseline, all_frames['rmse'], initial_ms, elapsed))


def main():
    p = argparse.ArgumentParser()
    p.add_argument('root', type=Path)
    p.add_argument('--prefix', default='lt9-')
    args = p.parse_args()
    rows = []
    for folder in sorted({p.parent for p in args.root.glob('*/*/*.csv')}):
        if folder.parent.name == 'base':
            continue
        base = args.root.parent / (args.prefix+folder.name)
        if (base/'scene.json').exists():
            rows.extend(sweep(base, folder))
    if not rows:
        raise SystemExit('No complete sweeps')
    with (args.root/'results.csv').open('w', newline='') as f:
        w = csv.DictWriter(f, tuple(rows[0]))
        w.writeheader()
        w.writerows(rows)


if __name__ == '__main__':
    main()
