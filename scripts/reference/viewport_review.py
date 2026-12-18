"""Validate paired live viewport captures and build their offline Cycles review in Blender."""
import argparse
import csv
import filecmp
import json
import math
from pathlib import Path
import sys

import numpy as np

sys.path.insert(0, str(Path(__file__).parent))
from native_review import error_profile
from native_scenes import SCENES, SIZES


def indexed(rows, case):
    expected = {(f'{scene}-{h}', api, str(spp))
                for scene in SCENES for h in SIZES for api in ('dx12', 'vulkan')
                for spp in ([1, 4] if case == 'hybrid' else [1])}
    result = {}
    for r in rows:
        key = (r['scene'], r['api'], r['spp'])
        if key not in expected:
            raise ValueError(f'duplicate or unexpected case {key}')
        expected.remove(key)
        if r['mode'] != ('path' if case == 'path' else 'hybrid'):
            raise ValueError(f'wrong transport in {key}')
        for field in ('median', 'fps', 'peak_bytes', 'p95', 'p99', 'energy', 'rmse', 'transport_ms'):
            if not 0 < float(r[field]) < math.inf:
                raise ValueError(f'invalid {field} in {key}')
        result[key] = r
    if expected:
        raise ValueError(f'missing measurements {expected}')
    return result


def load(root, case, run):
    with (root/f'{case}-{run}'/'results.csv').open(newline='') as f:
        return indexed(csv.DictReader(f), case)


def delta(paths, size):
    for path in paths:
        if path.stat().st_size != size*12:
            raise ValueError(f'truncated RGB capture {path}')
    a, b = (np.fromfile(p, '<f4').reshape(-1, 3) for p in paths)
    if not (np.isfinite(a).all() and np.isfinite(b).all()):
        raise ValueError(f'nonfinite captures {paths}')
    diff = a - b
    return (math.sqrt(np.einsum('ij,ij->', diff, diff, dtype=np.float64) / (3*size)),
            int(np.count_nonzero(np.any(np.abs(diff) > .01, axis=1))))


def pairs(root, case, repeat):
    before = load(root, case, 'before')
    after = load(root, case, 'final' if repeat else 'after')
    for key, new in after.items():
        scene, api, spp = key
        old = before[key]
        if any(old[k] != new[k] for k in ('frames', 'width', 'height', 'cycles_spp')):
            raise ValueError(f'unmatched baseline {key}')
        if repeat and int(new['verified_frames']) != (2 if case == 'pan' else 1):
            raise ValueError(f'unverified rerun {key}')
        meta = json.loads((root/'library'/scene/'scene.json').read_text())
        if (len(meta['cameras']) != 1 or int(new['cycles_spp']) != meta['samples']
                or any(int(new[k]) != meta[k] for k in ('width', 'height'))
                or int(new['frames']) < 2):
            raise ValueError(f'invalid reference for {key}')
        pixels = meta['width'] * meta['height']
        paths = [root/f'{case}-{phase}'/scene/f'{api}-{spp}-0.rgb'
                 for phase in ('before', 'after')]
        difference, count = delta(paths, pixels)
        shifted, moved_count = None, None
        if case == 'path' and not filecmp.cmp(*paths, shallow=False):
            raise ValueError(f'changed raw path {key}')
        if case == 'pan':
            shifted, moved_count = delta([p.with_name(f'{api}-{spp}-1.rgb') for p in paths], pixels)
            for phase, path in zip(('before', 'after'), paths):
                fixed = root/f'hybrid-{phase}'/scene/path.name
                if not filecmp.cmp(path, fixed, shallow=False):
                    raise ValueError(f'wrong held pose {path}')
        for phase, row in [('after', new), ('before', old)]:
            row.setdefault('initial_passes', '')
            row.pop('verified_frames', None)
            run = f'{case}-{phase}'
            row.update(run=run, phase=phase, library='library', stage='', cameras=1,
                       model=meta['scene'], hdri=meta['environment']['source'],
                       yaw=[round(math.degrees(meta['cameras'][0]['environment_yaw']), 3)],
                       triangles=sum(m['count'] for m in meta['meshes'])//3,
                       pair_rmse=difference, changed_pixels_gt_001=count,
                       shifted_pair_rmse=shifted, shifted_changed_pixels_gt_001=moved_count)
            row.update(error_profile(root, row))
            row.update(stage=case, image_root=run)
            yield row


def build(root, repeat):
    import images
    rows = []
    folders = set()
    for case in ('hybrid', 'path', 'pan'):
        print('Validating', case, flush=True)
        for r in pairs(root, case, repeat):
            rows.append(r)
            if case != 'pan':
                folders.add(root/r['run']/r['scene'])
    for folder in sorted(folders):
        print('Preview', folder, flush=True)
        info = json.loads((root/'library'/folder.name/'scene.json').read_text())
        images.main(folder, archive=False, info=info)
    with (root/'viewport.csv').open('w', newline='') as f:
        writer = csv.DictWriter(f, tuple(rows[0]), lineterminator='\n')
        writer.writeheader()
        writer.writerows(rows)
    static = [r for r in rows if r['stage'] != 'pan']
    page = Path(__file__).with_name('native_review.html').read_text(encoding='utf-8')
    data = json.dumps(static, allow_nan=False).replace('<', r'\u003c')
    page = page.replace('measurements.csv', 'viewport.csv').replace('原生光追对照', 'Hybrid 与 Path 帧对照')
    page = page.replace('旋转序列的指标覆盖全部角度，选择角度只切换预览。', '预览为固定机位。完整 CSV 另含相机平移测试。')
    (root/'viewport.html').write_text(page.replace('/*DATA*/', data), encoding='utf-8')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('root', type=Path)
    parser.add_argument('--repeat', action='store_true', help='use the verified rerun timings')
    args = parser.parse_args(sys.argv[sys.argv.index('--')+1:])
    build(args.root.resolve(), args.repeat)
