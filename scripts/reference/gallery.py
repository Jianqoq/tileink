"""Generate a local review page. Only completed paired sequences are selectable."""
import argparse
import csv
import json
from pathlib import Path


def build(root, prefix):
    stages = {}
    # Keep the gallery and the published measurements in sync when a run
    # also contains discarded calibration or diagnostic directories.
    measured = None
    if (root/'results.csv').exists():
        with (root/'results.csv').open(newline='') as f:
            measured = {(r['scene'], r['stage']) for r in csv.DictReader(f)}
    for csv_path in sorted(root.glob('*/*/vulkan.csv')):
        folder = csv_path.parent
        scene, stage = folder.name, folder.parent.name
        if stage == 'base' or (measured is not None and (scene, stage) not in measured):
            continue
        reference = root.parent / (prefix+scene)
        meta = json.loads((reference / 'scene.json').read_text())
        n = len(meta['cameras'])
        if not n or not all((reference/f'cycles-{i}.png').exists() for i in range(n)):
            raise ValueError(f'{scene} is missing reference images')
        with csv_path.open(newline='') as f:
            counts = [int(r['spp']) for r in csv.DictReader(f)]
        if counts and all((folder/f'{api}-{s}-{i}.png').exists()
                          for s in counts for i in range(n) for api in ('dx12','vulkan')):
            entry = stages.setdefault(scene, dict(frames=n, samples=meta['samples'], modes=[], counts={}))
            entry['modes'].append(stage)
            entry['counts'][stage] = counts
    if not stages:
        raise ValueError("No complete preview pairs")
    page = (Path(__file__).parent/'gallery.html').read_text(encoding='utf-8')
    data = json.dumps([stages, prefix]).replace('<', r'\u003c')
    (root/'review.html').write_text(page.replace('/*DATA*/', data), encoding='utf-8')


if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('root', type=Path)
    parser.add_argument('--prefix', default='lt9-')
    args = parser.parse_args()
    build(args.root, args.prefix)
