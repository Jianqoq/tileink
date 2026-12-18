"""Run in Blender. Pair native sweeps with their exact Cycles inputs for offline review."""
import argparse
import csv
import json
import math
from pathlib import Path
import sys

import numpy as np

sys.path.insert(0, str(Path(__file__).parent))
from performance import equal_cost


def error_profile(root, row):
    """Separate fixed reference highlights from the estimator's own outliers."""
    path = root/row['run']/row['stage']/row['scene']
    reference = root/row['library']/row['scene']
    errors = []
    highlight_sum = log_sum = 0.
    highlight_count = 0
    luma = np.array([.2126, .7152, .0722], dtype=np.float64)
    for i in range(int(row['cameras'])):
        rgb = np.fromfile(path/f"{row['api']}-{row['spp']}-{i}.rgb", '<f4').reshape(-1, 3)
        ref = np.fromfile(reference/f'cycles-{i}.rgb', '<f4').reshape(-1, 3)
        delta = rgb-ref
        squared = np.einsum('ij,ij->i', delta, delta, dtype=np.float64)
        errors.append(squared)
        # Keep ties. Selecting on measured luminance would favor a noisy
        # sample that moved the highlight away from its reference location.
        y = np.einsum('ij,j->i', ref, luma)
        n = max(1, round(len(y)*.001))
        mask = y >= np.partition(y, -n)[-n]
        highlight_sum += squared[mask].sum()
        highlight_count += np.count_nonzero(mask)
        measured = np.einsum('ij,j->i', rgb, luma)
        log_sum += np.square(np.log2(1+np.maximum(0, measured)) -
                             np.log2(1+np.maximum(0, y))).sum()
    errors = np.concatenate(errors)
    total = errors.sum()
    if not math.isclose(math.sqrt(total/(3*len(errors))), float(row['rmse']), rel_tol=1e-6):
        raise ValueError(f'capture disagrees with reported RMSE in {path}')
    count = max(1, round(len(errors)*.0001))
    errors.partition(-count)
    return dict(tail_fraction=float(errors[-count:].sum()/total) if total else 0.,
                highlight_pixels=int(highlight_count),
                highlight_rmse=math.sqrt(highlight_sum/(3*highlight_count)),
                log_rmse=math.sqrt(log_sum/len(errors)))


def entries(root, pairs):
    seen = set()
    for library, run in pairs:
        with (root/run/'results.csv').open(newline='') as f:
            for row in csv.DictReader(f):
                scene = row['scene']
                folder = root/library/scene
                native = root/run/row['stage']/scene
                meta = json.loads((folder/'scene.json').read_text())
                if meta != json.loads((native/'scene.json').read_text()):
                    raise ValueError(f'mismatched scene for {native}')
                key = (library, scene, row['stage'], row['api'], row['spp'])
                if key in seen:
                    raise ValueError(f'duplicate measurement {key}')
                seen.add(key)
                for k in ('median', 'p95', 'p99', 'fps', 'peak_bytes', 'energy', 'rmse'):
                    value = float(row[k])
                    if not math.isfinite(value) or value < 0:
                        raise ValueError(f'invalid {k} in {key}')
                if any(int(row[k]) != meta[k] for k in ('width','height')) or (
                        int(row['cycles_spp']) != meta['samples'] or
                        int(row['cameras']) != len(meta['cameras'])):
                    raise ValueError(f'invalid reference for {key}')
                for i in range(len(meta['cameras'])):
                    for path in (folder/f'cycles-{i}.rgb', native/f"{row['api']}-{row['spp']}-{i}.rgb"):
                        if path.stat().st_size != meta['width']*meta['height']*12:
                            raise ValueError(f'incomplete frame {path}')
                yield dict(run=run, library=library, model=meta['scene'],
                           yaw=[round(math.degrees(c['environment_yaw']), 3) for c in meta['cameras']],
                           **row)
    if not seen:
        raise ValueError('no measurements to review')


def allocation_stats(root, row):
    """Nominal and allocated paths are different quantities after early stopping."""
    nominal = int(row['spp'])
    if row['stage'] != 'adaptive2' or nominal < 3 or float(row['target_error']) == 0:
        return nominal, 0., 0.
    folder = root/row['run']/row['stage']/row['scene']
    pixels = int(row['width'])*int(row['height'])
    paths = reduced = extra = 0
    count = int(row['cameras'])
    for i in range(count):
        path = folder/f"{row['api']}-{nominal}-{i}.paths"
        n, less, more = map(int, path.read_text().split(','))
        # A pair can spend only its own savings. Every losing lane releases
        # at least one sample and at most half its nominal budget.
        if (min(less, more) < 0 or more > less or less+more > pixels or
                not pixels*nominal - less*(nominal//2) + more <= n <= pixels*nominal):
            raise ValueError(f'invalid adaptive totals in {path}')
        paths += n
        reduced += less
        extra += more
    total = pixels*count
    return paths/total, reduced/total, extra/total


def paired_rows(root, current, baseline):
    def key(r):
        return tuple(r[k] for k in ('library','scene','stage','api','spp'))
    before = {key(r): r for r in entries(root, baseline)}
    after = list(entries(root, current))
    curves = {}
    for phase, rows in [('before', before.values()), ('after', after)]:
        for row in rows:
            curve = curves.setdefault((phase, key(row)[:-1]), {})
            curve[int(row['spp'])] = dict(median=float(row['median']), rmse=float(row['rmse']))
    for r in after:
        old = before.pop(key(r), None)
        if old is None or any(old[k] != r[k] for k in ('frames','settle','cameras','cycles_spp')):
            raise ValueError(f'unmatched baseline for {key(r)}')
        if r['stage']=='adaptive2' and not r.get('target_error'):
            raise ValueError('record the new target with --target-error')
        for phase, row in [('after', r), ('before', old)]:
            row['phase'] = phase
            row.setdefault('target_error', None)
            stats = allocation_stats(root, row) if phase=='after' else (None, None, None)
            row['actual_spp'], row['reduced_fraction'], row['extra_fraction'] = stats
            row['mse_ms'] = float(row['median'])*float(row['rmse'])**2
            # Compare both curves at the same reference error. Never infer an
            # unmeasured SPP or extrapolate beyond the captured budgets.
            row['baseline_rmse'] = float(old['rmse'])
            row['matched_ms'], row['matched_spp'] = equal_cost(
                curves[phase, key(row)[:-1]], row['baseline_rmse'])
            yield row
    if before:
        raise ValueError('baseline has unmatched measurements')


def build(root, pairs, baseline=None):
    import images
    rows = list(paired_rows(root, pairs, baseline) if baseline else entries(root, pairs))
    folders = {}
    for r in rows:
        r.update(error_profile(root, r))
        folders[root/r['library']/r['scene']] = None
        folders[root/r['run']/r['stage']/r['scene']] = None
    for folder in folders:
        print('Preview', folder, flush=True)
        images.main(folder, archive=False)
    page = Path(__file__).with_suffix('.html').read_text(encoding='utf-8')
    data = json.dumps(rows, allow_nan=False).replace('<', r'\u003c')
    name, table = ('adaptive.html', 'adaptive.csv') if baseline else ('index.html', 'measurements.csv')
    page = page.replace('measurements.csv', table)
    (root/name).write_text(page.replace('/*DATA*/', data), encoding='utf-8')
    with (root/table).open('w', newline='') as f:
        writer = csv.DictWriter(f, tuple(rows[0]), lineterminator='\n')
        writer.writeheader()
        writer.writerows(rows)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('root', type=Path)
    parser.add_argument('--pair', action='append', nargs=2, required=True, metavar=('LIBRARY','RUN'))
    parser.add_argument('--baseline', action='append', nargs=2, metavar=('LIBRARY','RUN'))
    args = parser.parse_args(sys.argv[sys.argv.index('--')+1:])
    build(args.root.resolve(), args.pair, args.baseline)
