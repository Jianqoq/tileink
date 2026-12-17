"""Build a standalone comparison page from the measured, paired CSV rows."""
import csv
import json
import math
from pathlib import Path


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
    template = Path(__file__).with_name('performance.html').read_text(encoding='utf8')
    data = json.dumps(measurements, allow_nan=False).replace('<', r'\u003c')
    (root / 'comparison.html').write_text(template.replace('/*DATA*/', data), encoding='utf8')


if __name__ == '__main__':
    import sys
    comparison(Path(sys.argv[1]))
