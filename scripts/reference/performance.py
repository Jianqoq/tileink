"""Build a standalone comparison page from the measured, paired CSV rows."""
import csv
import json
import math
from pathlib import Path


def equal_cost(curve, target):
    """Fastest measured median meeting the requested sequence RMSE.

    Neither monotone convergence nor equal cost per sample is assumed.
    Missing thresholds stay empty. Never extrapolate a high-SPP time.
    """
    if not math.isfinite(target) or target < 0:
        raise ValueError('invalid error target')
    candidates = [(point['median'], spp) for spp, point in curve.items()
                  if point.get('rmse') is not None and 0 <= point['rmse'] <= target
                  and point.get('median') and point['median'] > 0]
    return min(candidates, default=(None, None))


def at_budget(curve, budget, statistic):
    """Best measured sequence error under a GPU time cap, including ties."""
    candidates = [(p['rmse'], p[statistic], spp) for spp, p in curve.items()
                  if p.get('rmse') is not None and p['rmse'] >= 0
                  and p.get(statistic) and 0 < p[statistic] <= budget]
    return min(candidates)[2] if candidates else None


def export_budgets(root, measurements):
    lookup = {}
    fields = ['median', 'p95', 'p99', 'static_rmse', 'motion', 'rmse']
    with (root/'budgets.csv').open('w', newline='') as f:
        w = csv.writer(f)
        w.writerow(['scene','stage','api','statistic','budget_ms','spp',*fields])
        for scene, stages in measurements.items():
            for name, stage in stages.items():
                for api, curve in stage.items():
                    for stat in ['median','p95','p99']:
                        for budget in [4,8,12,16]:
                            spp = at_budget(curve, budget, stat)
                            row = curve.get(spp, {})
                            lookup['/'.join([scene,name,api,stat,str(budget)])] = spp
                            w.writerow([scene,name,api,stat,budget,spp,*(row.get(k) for k in fields)])
    return lookup


def export_costs(root, measurements):
    with (root/'equal-quality.csv').open('w', newline='') as f:
        w = csv.writer(f)
        w.writerow(['scene','api','baseline','candidate','target_spp','target_rmse',
                    'baseline_ms','baseline_spp','candidate_ms','candidate_spp','speedup'])
        for scene, stages in measurements.items():
            for baseline, reference in stages.items():
                for candidate, measured in stages.items():
                    if candidate == baseline:
                        continue
                    for api, curve in reference.items():
                        for spp, point in curve.items():
                            target = point.get('rmse')
                            if target is None:
                                continue
                            a, b = equal_cost(curve, target), equal_cost(measured[api], target)
                            w.writerow([scene,api,baseline,candidate,spp,target,*a,*b,
                                        a[0]/b[0] if a[0] and b[0] else None])


def comparison(root):
    with (root / 'results.csv').open(newline='') as f:
        measurements = {}
        for row in csv.DictReader(f):
            stage, scene = row.pop('stage'), row.pop('scene')
            if stage == 'base':  # discarded cold calibration
                continue
            api = row.pop('api')
            spp = int(row.pop('spp'))
            if spp < 1 or api not in ('dx12', 'vulkan'):
                raise ValueError('unexpected benchmark key')
            bucket = measurements.setdefault(scene, {}).setdefault(stage, {}).setdefault(api, {})
            if spp in bucket:
                raise ValueError(f'duplicate {stage}/{scene}/{api}/{spp}')
            values = {k: float(v) if v else None for k, v in row.items()}
            if any(v is not None and not math.isfinite(v) for v in values.values()):
                raise ValueError('non-finite benchmark result')
            bucket[spp] = values
    for scene, stages in measurements.items():
        for name, group in stages.items():
            if not group.get('dx12') or group['dx12'].keys() != group.get('vulkan', {}).keys():
                raise ValueError(f'unpaired {scene}/{name}')
    if not measurements:
        raise ValueError('no complete measurements')
    export_costs(root, measurements)
    template = Path(__file__).with_name('performance.html').read_text(encoding='utf8')
    budgets = json.dumps(export_budgets(root, measurements)).replace('<', r'\u003c')
    template = template.replace('/*BUDGETS*/', budgets)
    references = {}
    for scene in measurements:
        path = root.parent / ('lt9-' + scene) / 'scene.json'
        if path.is_file():
            meta = json.loads(path.read_text(encoding='utf8'))
            references[scene] = [meta['width'], meta['height'], len(meta['cameras']), meta['samples']]
    template = template.replace('/*REFERENCE*/', json.dumps(references).replace('<', r'\u003c'))
    data = json.dumps(measurements, allow_nan=False).replace('<', r'\u003c')
    (root / 'comparison.html').write_text(template.replace('/*DATA*/', data), encoding='utf8')


if __name__ == '__main__':
    import sys
    comparison(Path(sys.argv[1]))
